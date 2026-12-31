//! Image-only PDF. Only bounded dimensions and RGB hex enter the document.
//! Neither page markup, file names nor externally supplied PDF objects are copied.
use std::io::Write;

#[derive(Default)]
pub(super) struct Pages(Vec<(u32, u32, Vec<u8>)>);

impl Pages {
    pub fn push(&mut self, width: u32, height: u32, pixels: Vec<u8>) {
        self.0.push((width, height, pixels));
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn finish(self) -> Vec<u8> {
        let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::new();
        let mut object = |out: &mut Vec<u8>| {
            offsets.push(out.len());
            writeln!(out, "{} 0 obj", offsets.len()).unwrap();
        };
        object(&mut pdf);
        pdf.extend_from_slice(b"<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
        object(&mut pdf);
        write!(pdf, "<< /Type /Pages /Count {} /Kids [", self.len()).unwrap();
        for i in 0..self.len() {
            write!(pdf, "{} 0 R ", 3 + 3 * i).unwrap();
        }
        pdf.extend_from_slice(b"] >>\nendobj\n");
        for (i, (w, h, rgba)) in self.0.into_iter().enumerate() {
            let content = 4 + 3 * i;
            let image = content + 1;
            object(&mut pdf);
            writeln!(pdf, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /XObject << /Pic {image} 0 R >> >> /Contents {content} 0 R >>\nendobj").unwrap();
            object(&mut pdf);
            let draw = format!("q {w} 0 0 {h} 0 0 cm /Pic Do Q");
            writeln!(
                pdf,
                "<< /Length {} >>\nstream\n{draw}\nendstream\nendobj",
                draw.len()
            )
            .unwrap();
            object(&mut pdf);
            let length = rgba.len() / 4 * 6 + 1;
            writeln!(pdf, "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length {length} >>\nstream").unwrap();
            const HEX: &[u8] = b"0123456789ABCDEF";
            pdf.reserve(length);
            for pixel in rgba.as_chunks::<4>().0 {
                let alpha = u32::from(pixel[3]);
                for c in &pixel[..3] {
                    let v = ((u32::from(*c) * alpha + 255 * (255 - alpha) + 127) / 255) as usize;
                    pdf.push(HEX[v >> 4]);
                    pdf.push(HEX[v & 15]);
                }
            }
            pdf.extend_from_slice(b">\nendstream\nendobj\n");
        }
        let xref = pdf.len();
        let size = offsets.len() + 1;
        writeln!(pdf, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
        for offset in offsets {
            writeln!(pdf, "{offset:010} 00000 n ").unwrap();
        }
        writeln!(
            pdf,
            "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
        )
        .unwrap();
        pdf
    }
}
