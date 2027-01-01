//! Compare open file descriptors. Never copy security attributes to a staging
//! path. Mode bits for ordinary notes are restored by the publishing code.
use super::{Result, err, fs};
use rustix::fs::{fgetxattr, fgetxattr_query, flistxattr, flistxattr_query};
use std::os::unix::fs::MetadataExt;

const LIMIT: usize = 1024 * 1024;
const CHANGED: &str =
    "Замена изменит владельца, группу, права или атрибуты файла. Исходник сохранён";
const UNKNOWN: &str = "Не удалось проверить атрибуты файла. Изменение отменено";

fn names(file: &fs::File) -> Result<Vec<u8>> {
    let len = match flistxattr_query(file) {
        Ok(len) => len,
        Err(e) if e == rustix::io::Errno::NOTSUP || e == rustix::io::Errno::OPNOTSUPP => {
            return Ok(Vec::new());
        }
        Err(_) => return Err(UNKNOWN.into()),
    };
    if len == 0 {
        return Ok(Vec::new());
    }
    if len > 65536 {
        return Err(UNKNOWN.into());
    }
    let mut list = vec![0u8; len];
    if flistxattr(file, list.as_mut_slice()).map_err(|_| UNKNOWN)? != len || list.last() != Some(&0)
    {
        return Err(UNKNOWN.into());
    }
    Ok(list)
}

fn attrs(file: &fs::File) -> Result<std::collections::BTreeMap<Vec<u8>, Vec<u8>>> {
    let mut result = std::collections::BTreeMap::new();
    let mut remaining = LIMIT;
    for name in names(file)?.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let size = fgetxattr_query(file, name).map_err(|_| UNKNOWN)?;
        if result.len() >= 256 || size > remaining {
            return Err(UNKNOWN.into());
        }
        remaining -= size;
        let mut bytes = vec![0u8; size.max(1)];
        if fgetxattr(file, name, bytes.as_mut_slice()).map_err(|_| UNKNOWN)? != size {
            return Err(UNKNOWN.into());
        }
        bytes.truncate(size);
        if result.insert(name.to_vec(), bytes).is_some() {
            return Err(UNKNOWN.into());
        }
    }
    Ok(result)
}

// Darwin ACLs are separate from extended attributes. Compare the returned
// security records as opaque bytes, without following the path a second time.
#[cfg(target_os = "macos")]
fn acl(file: &fs::File) -> Result<Vec<u32>> {
    use std::os::fd::AsRawFd;
    let mut request = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_EXTENDED_SECURITY,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buffer = vec![0u32; 16384];
    let capacity = buffer.len() * size_of::<u32>();
    // SAFETY: both buffers are aligned, initialized and exclusively borrowed.
    // The fd is live for this call and no pointer into the result is followed.
    let rc = unsafe {
        libc::fgetattrlist(
            file.as_raw_fd(),
            std::ptr::addr_of_mut!(request).cast(),
            buffer.as_mut_ptr().cast(),
            capacity,
            0,
        )
    };
    if rc != 0 {
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOATTR) {
            return Ok(vec![]);
        }
        return Err(UNKNOWN.into());
    }
    let bytes = buffer[0] as usize;
    if !(12..=capacity).contains(&bytes) {
        return Err(UNKNOWN.into());
    }
    let offset = buffer[1] as usize;
    let len = buffer[2] as usize;
    if len > 0 && (offset < 8 || offset.saturating_add(len) > bytes - 4) {
        return Err(UNKNOWN.into());
    }
    buffer.truncate(bytes.div_ceil(4));
    Ok(buffer)
}

fn check(original: &fs::File, replacement: &fs::File) -> Result<()> {
    let a = original.metadata().map_err(err)?;
    let b = replacement.metadata().map_err(err)?;
    if !a.is_file()
        || !b.is_file()
        || a.nlink() != 1
        || b.nlink() != 1
        || a.uid() != b.uid()
        || a.gid() != b.gid()
        || (a.mode() | b.mode()) & 0o7000 != 0
    {
        return Err(CHANGED.into());
    }
    #[cfg(target_os = "macos")]
    if acl(original)? != acl(replacement)? {
        return Err(CHANGED.into());
    }
    if attrs(original)? != attrs(replacement)? {
        return Err(CHANGED.into());
    }
    Ok(())
}

pub(crate) fn compatible(original: &fs::File, replacement: &fs::File) -> Result<()> {
    let before = super::change_stamp(original)?;
    let temp = super::change_stamp(replacement)?;
    check(original, replacement)?;
    if before != super::change_stamp(original)? || temp != super::change_stamp(replacement)? {
        return Err(UNKNOWN.into());
    }
    Ok(())
}
