// Isolated Windows thumbnail worker. No URL, filename or temporary copy
// crosses the process boundary. Media Foundation is optional on Windows N.
#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl.h>
#include <algorithm>
#include <cstdint>
#include <cstring>

using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Make;

namespace {
class Input final : public Microsoft::WRL::RuntimeClass<
    Microsoft::WRL::RuntimeClassFlags<Microsoft::WRL::ClassicCom>, IStream> {
    HANDLE handle = GetStdHandle(STD_INPUT_HANDLE);
    SRWLOCK lock = SRWLOCK_INIT;
public:
    HRESULT STDMETHODCALLTYPE Read(void* data, ULONG size, ULONG* read) override {
        DWORD n = 0;
        AcquireSRWLockExclusive(&lock);
        BOOL ok = ReadFile(handle, data, size, &n, nullptr);
        ReleaseSRWLockExclusive(&lock);
        if (read) *read = n;
        if (!ok) return STG_E_READFAULT;
        return n == size ? S_OK : S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE Seek(LARGE_INTEGER move, DWORD origin, ULARGE_INTEGER* out) override {
        if (origin > STREAM_SEEK_END) return STG_E_INVALIDFUNCTION;
        LARGE_INTEGER pos{};
        AcquireSRWLockExclusive(&lock);
        BOOL ok = SetFilePointerEx(handle, move, &pos, origin);
        ReleaseSRWLockExclusive(&lock);
        if (!ok) return STG_E_SEEKERROR;
        if (out) out->QuadPart = pos.QuadPart;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Stat(STATSTG* info, DWORD) override {
        if (!info) return E_POINTER;
        LARGE_INTEGER length{};
        if (!GetFileSizeEx(handle, &length)) return STG_E_READFAULT;
        *info = {};
        info->type = STGTY_STREAM;
        info->cbSize.QuadPart = length.QuadPart;
        info->grfMode = STGM_READ;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Write(const void*, ULONG, ULONG*) override { return STG_E_ACCESSDENIED; }
    HRESULT STDMETHODCALLTYPE SetSize(ULARGE_INTEGER) override { return STG_E_ACCESSDENIED; }
    HRESULT STDMETHODCALLTYPE CopyTo(IStream*, ULARGE_INTEGER, ULARGE_INTEGER*, ULARGE_INTEGER*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Commit(DWORD) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Revert() override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE LockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE UnlockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Clone(IStream**) override { return E_NOTIMPL; }
};

struct Api {
    HMODULE platform = LoadLibraryExW(L"mfplat.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    HMODULE reader = LoadLibraryExW(L"mfreadwrite.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    template<class T> static T load(HMODULE module, const char* name) {
        return module ? reinterpret_cast<T>(GetProcAddress(module, name)) : nullptr;
    }
#define PROC_FROM(module, name) decltype(&name) name##Fn = load<decltype(&name)>(module,#name)
    PROC_FROM(platform, MFStartup);
    PROC_FROM(platform, MFShutdown);
    PROC_FROM(platform, MFCreateMFByteStreamOnStream);
    PROC_FROM(platform, MFCreateAttributes);
    PROC_FROM(platform, MFCreateMediaType);
    PROC_FROM(reader, MFCreateSourceReaderFromByteStream);
#undef PROC_FROM
    bool ready() const {
        return MFStartupFn && MFShutdownFn && MFCreateMFByteStreamOnStreamFn &&
            MFCreateAttributesFn && MFCreateMediaTypeFn && MFCreateSourceReaderFromByteStreamFn;
    }
};

bool scale(IMFMediaType* type, IMFSample* sample, UINT32 rotation, BYTE* dst, UINT32* size) {
    UINT64 packed = 0;
    GUID subtype{};
    if (FAILED(type->GetGUID(MF_MT_SUBTYPE, &subtype)) || subtype != MFVideoFormat_RGB32 ||
        FAILED(type->GetUINT64(MF_MT_FRAME_SIZE, &packed))) return false;
    const UINT32 w = UINT32(packed >> 32), h = UINT32(packed);
    if (!w || !h || w > 8192 || h > 8192 || UINT64(w)*h > 33554432) return false;
    if (rotation % 90 || rotation >= 360) return false;
    const bool sideways = rotation == 90 || rotation == 270;
    const UINT32 rw = sideways ? h : w, rh = sideways ? w : h;
    UINT64 aspect = 0;
    type->GetUINT64(MF_MT_PIXEL_ASPECT_RATIO, &aspect);
    double ratio = UINT32(aspect) && UINT32(aspect >> 32)
        ? double(aspect >> 32) / UINT32(aspect) : 1.;
    if (ratio < 0.01 || ratio > 100.) return false;
    double displayW = sideways ? h : w*ratio, displayH = sideways ? w*ratio : h;
    const double factor = std::min({1.,640./displayW,360./displayH});
    const UINT32 ow = std::clamp(UINT32(displayW*factor + .5),1u,640u);
    const UINT32 oh = std::clamp(UINT32(displayH*factor + .5),1u,360u);
    ComPtr<IMFMediaBuffer> buffer;
    if (FAILED(sample->ConvertToContiguousBuffer(&buffer))) return false;
    UINT32 bits = 0;
    // The linear RGB32 representation is bottom up unless a stride is specified.
    LONG stride = SUCCEEDED(type->GetUINT32(MF_MT_DEFAULT_STRIDE, &bits)) ? LONG(bits) : -LONG(w*4);
    UINT64 pitch = stride < 0 ? UINT64(-INT64(stride)) : UINT64(stride);
    BYTE* src = nullptr;
    DWORD length = 0;
    if (pitch < w*4 || FAILED(buffer->Lock(&src,nullptr,&length))) return false;
    bool valid = src && pitch*(h-1)+w*4 <= length;
    if (valid) {
        for (UINT32 y=0; y<oh; ++y) {
            const UINT32 v = (2*y+1)*rh/(2*oh);
            for (UINT32 x=0; x<ow; ++x) {
                const UINT32 u = (2*x+1)*rw/(2*ow);
                UINT32 sx = u, sy = v;
                if (rotation == 90) { sx = v; sy = h-1-u; }
                if (rotation == 180) { sx = w-1-u; sy = h-1-v; }
                if (rotation == 270) { sx = w-1-v; sy = u; }
                const BYTE* p = src + (stride < 0 ? h-1-sy : sy)*pitch + sx*4;
                std::memcpy(dst,p,3);
                dst[3] = 255;
                dst += 4;
            }
        }
        size[0] = ow;
        size[1] = oh;
    }
    buffer->Unlock();
    return valid;
}

bool decode(const Api& api, LONGLONG start, LONGLONG end, BYTE* dst, UINT32* size) {
    auto input = Make<Input>();
    BYTE header[12]{};
    if (!input || input->Read(header,sizeof(header),nullptr) != S_OK ||
        FAILED(input->Seek({},STREAM_SEEK_SET,nullptr))) return false;
    if (std::memcmp(header+4,"ftyp",4) && std::memcmp(header,"\x1a\x45\xdf\xa3",4)) return false;
    ComPtr<IMFByteStream> stream;
    ComPtr<IMFAttributes> attrs;
    ComPtr<IMFSourceReader> reader;
    ComPtr<IMFMediaType> output;
    if (FAILED(api.MFCreateMFByteStreamOnStreamFn(input.Get(), &stream)) ||
        FAILED(api.MFCreateAttributesFn(&attrs,2)) ||
        FAILED(attrs->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE)) ||
        FAILED(attrs->SetUINT32(MF_SOURCE_READER_DISABLE_DXVA, TRUE)) ||
        FAILED(api.MFCreateSourceReaderFromByteStreamFn(stream.Get(),attrs.Get(),&reader))) return false;
    const DWORD video = MF_SOURCE_READER_FIRST_VIDEO_STREAM;
    if (FAILED(reader->SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS,FALSE)) ||
        FAILED(reader->SetStreamSelection(video,TRUE))) return false;
    ComPtr<IMFMediaType> native;
    UINT32 rotation = 0;
    if (SUCCEEDED(reader->GetNativeMediaType(video,0,&native)))
        native->GetUINT32(MF_MT_VIDEO_ROTATION,&rotation);
    if (FAILED(api.MFCreateMediaTypeFn(&output)) ||
        FAILED(output->SetGUID(MF_MT_MAJOR_TYPE,MFMediaType_Video)) ||
        FAILED(output->SetGUID(MF_MT_SUBTYPE,MFVideoFormat_RGB32)) ||
        FAILED(reader->SetCurrentMediaType(video,nullptr,output.Get()))) return false;
    if (start) {
        PROPVARIANT position{};
        position.vt = VT_I8;
        position.hVal.QuadPart = start;
        if (FAILED(reader->SetCurrentPosition(GUID_NULL,position))) return false;
    }
    // A seek can land on an earlier key frame. Decode forward to the segment.
    for (unsigned i=0; i<600; ++i) {
        DWORD flags = 0;
        LONGLONG at = 0;
        ComPtr<IMFSample> sample;
        if (FAILED(reader->ReadSample(video,0,nullptr,&flags,&at,&sample)) ||
            flags & (MF_SOURCE_READERF_ERROR | MF_SOURCE_READERF_ENDOFSTREAM)) return false;
        if (!sample) continue;
        if (end && at >= end) return false;
        if (at < start) {
            LONGLONG duration = 0;
            if (FAILED(sample->GetSampleDuration(&duration)) || duration <= 0 ||
                at <= start-duration) continue;
        }
        ComPtr<IMFMediaType> actual;
        return SUCCEEDED(reader->GetCurrentMediaType(video,&actual)) &&
            scale(actual.Get(),sample.Get(),rotation,dst,size);
    }
    return false;
}
}

extern "C" int ck_movie_frame(int64_t start, int64_t end, BYTE* dst, UINT32* size) {
    if (GetFileType(GetStdHandle(STD_INPUT_HANDLE)) != FILE_TYPE_DISK ||
        GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) != FILE_TYPE_PIPE) return 0;
    if (FAILED(CoInitializeEx(nullptr,COINIT_MULTITHREADED))) return 0;
    Api api;
    bool ok = false;
    if (api.ready() && SUCCEEDED(api.MFStartupFn(MF_VERSION,MFSTARTUP_FULL))) {
        ok = decode(api,start,end,dst,size);
        api.MFShutdownFn();
    }
    CoUninitialize();
    return ok ? 1 : 0;
}
