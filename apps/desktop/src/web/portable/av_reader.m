// Isolated AVFoundation worker for local movies. The only input is stdin.
// A private resource loader supports random access without resolving a filename.
#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreVideo/CoreVideo.h>
#include <sys/stat.h>
#include <unistd.h>
#include <errno.h>
#include <string.h>
#include <math.h>

@interface CKMovieSource : NSObject <AVAssetResourceLoaderDelegate>
@property(nonatomic,copy) NSURL *url;
@property(nonatomic,copy) NSString *uti;
@property(nonatomic) int64_t length;
@end

@implementation CKMovieSource
- (BOOL)resourceLoader:(AVAssetResourceLoader *)loader
 shouldWaitForLoadingOfRequestedResource:(AVAssetResourceLoadingRequest *)request {
    if (![request.request.URL isEqual:self.url]) return NO;
    AVAssetResourceLoadingContentInformationRequest *info = request.contentInformationRequest;
    info.contentType = self.uti;
    info.contentLength = self.length;
    info.byteRangeAccessSupported = YES;
    AVAssetResourceLoadingDataRequest *data = request.dataRequest;
    if (data) {
        int64_t start = data.requestedOffset;
        int64_t pos = MAX(start, data.currentOffset);
        if (start < 0 || pos > self.length || data.requestedLength < 0) return NO;
        int64_t end = data.requestsAllDataToEndOfResource ? self.length :
            start + MIN(self.length - start, (int64_t)data.requestedLength);
        while (pos < end && !request.cancelled) {
            @autoreleasepool {
                NSMutableData *chunk = [NSMutableData dataWithLength:(NSUInteger)MIN(end-pos, 65536)];
                ssize_t n = pread(STDIN_FILENO, chunk.mutableBytes, chunk.length, pos);
                if (n < 0 && errno == EINTR) continue;
                if (n <= 0) {
                    [request finishLoadingWithError:[NSError errorWithDomain:NSPOSIXErrorDomain
                        code:EIO userInfo:nil]];
                    return YES;
                }
                chunk.length = (NSUInteger)n;
                [data respondWithData:chunk];
                pos += n;
            }
        }
    }
    if (!request.cancelled) [request finishLoading];
    return YES;
}
@end

static BOOL emit(const void *src, size_t length) {
    const uint8_t *p = src;
    while (length) {
        ssize_t n = write(STDOUT_FILENO, p, length);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return NO;
        p += n;
        length -= (size_t)n;
    }
    return YES;
}

static BOOL sendFrame(CMSampleBufferRef sample, int width, int height) {
    CVPixelBufferRef pixels = CMSampleBufferGetImageBuffer(sample);
    if (!pixels || CVPixelBufferGetPixelFormatType(pixels) != kCVPixelFormatType_32BGRA ||
        CVPixelBufferGetWidth(pixels) != (size_t)width || CVPixelBufferGetHeight(pixels) != (size_t)height ||
        CVPixelBufferLockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) return NO;
    size_t stride = CVPixelBufferGetBytesPerRow(pixels);
    const uint8_t *base = CVPixelBufferGetBaseAddress(pixels);
    BOOL ok = base && stride >= (size_t)width*4;
    for (int y=0; ok && y<height; ++y) ok = emit(base+stride*y, (size_t)width*4);
    CVPixelBufferUnlockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
    return ok;
}

static BOOL sendAudio(CMSampleBufferRef sample) {
    CMBlockBufferRef block = CMSampleBufferGetDataBuffer(sample);
    if (!block) return NO;
    size_t length = CMBlockBufferGetDataLength(block);
    if (length % 4 || length > (8 << 20)) return NO;
    uint8_t tmp[16384];
    for (size_t i=0; i<length; i+=sizeof(tmp)) {
        size_t size = MIN(length-i, sizeof(tmp));
        if (CMBlockBufferCopyDataBytes(block,i,size,tmp) != noErr || !emit(tmp,size)) return NO;
    }
    return YES;
}

static BOOL readMovie(int mode, int type, int64_t from, int64_t to, int speed,
                      int width, int height, int rate) {
    struct stat status;
    if (fstat(STDIN_FILENO,&status) || !S_ISREG(status.st_mode) || status.st_size <= 0) return NO;
    // Refuse text playlists and mislabeled files before AVFoundation probes them.
    unsigned char header[8];
    if (pread(STDIN_FILENO,header,sizeof(header),0) != sizeof(header)) return NO;
    const unsigned char *tag = header + 4;
    if (memcmp(tag,"ftyp",4) && memcmp(tag,"moov",4) && memcmp(tag,"mdat",4) &&
        memcmp(tag,"wide",4) && memcmp(tag,"free",4) && memcmp(tag,"skip",4)) return NO;
    __attribute__((objc_precise_lifetime)) CKMovieSource *source = [CKMovieSource new];
    source.length = status.st_size;
    source.uti = @[@"public.mpeg-4", @"com.apple.quicktime-movie", @"public.3gpp"][type];
    source.url = [NSURL URLWithString:@[@"ckmedia://local/stream.mp4",
        @"ckmedia://local/stream.mov", @"ckmedia://local/stream.3gp"][type]];
    AVURLAsset *asset = [AVURLAsset URLAssetWithURL:source.url options:@{
        AVURLAssetReferenceRestrictionsKey:@(AVAssetReferenceRestrictionForbidAll)
    }];
    [asset.resourceLoader setDelegate:source queue:dispatch_queue_create("ck.movie.read",DISPATCH_QUEUE_SERIAL)];
    if (!asset.playable || asset.hasProtectedContent || !CMTIME_IS_NUMERIC(asset.duration)) return NO;
    AVMediaType kind = mode == 2 ? AVMediaTypeAudio : AVMediaTypeVideo;
    AVAssetTrack *track = [asset tracksWithMediaType:kind].firstObject;
    if (!track || (mode != 0 && ![track isDecodable])) return NO;
    CGRect box = CGRectZero;
    if (mode != 2) {
        box = CGRectStandardize(CGRectApplyAffineTransform((CGRect){CGPointZero,track.naturalSize},track.preferredTransform));
        if (!isfinite(box.origin.x) || !isfinite(box.origin.y) ||
            !(box.size.width >= 1 && box.size.width <= 65536 &&
              box.size.height >= 1 && box.size.height <= 65536)) return NO;
    }
    if (mode == 0) {
        double fps = track.nominalFrameRate;
        if (!(fps >= 0.1 && fps <= 1000)) fps = 30;
        NSDictionary *entry = @{@"width":@(llround(box.size.width)), @"height":@(llround(box.size.height)),
            @"avg_frame_rate":[NSString stringWithFormat:@"%lld/1000",llround(fps*1000)]};
        double duration = CMTimeGetSeconds(asset.duration);
        if (!isfinite(duration) || duration <= 0) return NO;
        AVAssetTrack *sound = [asset tracksWithMediaType:AVMediaTypeAudio].firstObject;
        NSDictionary *metadata = @{@"streams":@[entry], @"format":@{@"duration":@(duration)},
            @"videoUnsupported":@(![track isDecodable]),
            @"hasAudio":@(sound != nil), @"audioUnsupported":@(sound && ![sound isDecodable])};
        NSData *json = [NSJSONSerialization dataWithJSONObject:metadata options:0 error:nil];
        return json && emit(json.bytes,json.length);
    }

    CMTime begin = CMTimeMake(from,1000);
    CMTime end = to ? CMTimeMinimum(CMTimeMake(to,1000),asset.duration) : asset.duration;
    if (CMTimeCompare(begin,end) >= 0) return NO;
    CMTimeRange clip = CMTimeRangeFromTimeToTime(begin,end);
    CMTimeRange overlap = CMTimeRangeGetIntersection(clip,track.timeRange);
    if (!CMTIMERANGE_IS_VALID(overlap) || CMTIMERANGE_IS_EMPTY(overlap)) return NO;
    AVMutableComposition *timeline = [AVMutableComposition composition];
    AVMutableCompositionTrack *lane = [timeline addMutableTrackWithMediaType:kind
        preferredTrackID:kCMPersistentTrackID_Invalid];
    CMTime gap = CMTimeSubtract(overlap.start,begin);
    if (![lane insertTimeRange:overlap ofTrack:track atTime:gap error:nil]) return NO;
    CMTimeRange span = CMTimeRangeMake(kCMTimeZero,timeline.duration);
    [lane scaleTimeRange:span toDuration:CMTimeMultiplyByRatio(span.duration,100,speed)];
    AVAssetReader *reader = [[AVAssetReader alloc] initWithAsset:timeline error:nil];
    AVAssetReaderOutput *output;
    if (mode == 2) {
        NSDictionary *settings = @{AVFormatIDKey:@(kAudioFormatLinearPCM), AVSampleRateKey:@(rate),
            AVNumberOfChannelsKey:@2, AVLinearPCMBitDepthKey:@16, AVLinearPCMIsFloatKey:@NO,
            AVLinearPCMIsBigEndianKey:@NO, AVLinearPCMIsNonInterleaved:@NO};
        AVAssetReaderAudioMixOutput *mix = [AVAssetReaderAudioMixOutput
            assetReaderAudioMixOutputWithAudioTracks:@[lane] audioSettings:settings];
        mix.audioTimePitchAlgorithm = AVAudioTimePitchAlgorithmSpectral;
        output = mix;
    } else {
        AVMutableVideoComposition *video = [AVMutableVideoComposition videoComposition];
        video.renderSize = CGSizeMake(width,height);
        video.frameDuration = CMTimeMake(1000,rate);
        AVMutableVideoCompositionInstruction *instruction = [AVMutableVideoCompositionInstruction videoCompositionInstruction];
        instruction.timeRange = CMTimeRangeMake(kCMTimeZero,timeline.duration);
        AVMutableVideoCompositionLayerInstruction *layer =
            [AVMutableVideoCompositionLayerInstruction videoCompositionLayerInstructionWithAssetTrack:lane];
        CGAffineTransform t = track.preferredTransform;
        t.tx -= box.origin.x;
        t.ty -= box.origin.y;
        t = CGAffineTransformConcat(t,CGAffineTransformMakeScale(width/box.size.width,height/box.size.height));
        [layer setTransform:t atTime:kCMTimeZero];
        instruction.layerInstructions = @[layer];
        video.instructions = @[instruction];
        AVAssetReaderVideoCompositionOutput *frames = [AVAssetReaderVideoCompositionOutput
            assetReaderVideoCompositionOutputWithVideoTracks:@[lane]
            videoSettings:@{(id)kCVPixelBufferPixelFormatTypeKey:@(kCVPixelFormatType_32BGRA)}];
        frames.videoComposition = video;
        output = frames;
    }
    output.alwaysCopiesSampleData = NO;
    if (![reader canAddOutput:output]) return NO;
    [reader addOutput:output];
    if (![reader startReading]) return NO;
    while (reader.status == AVAssetReaderStatusReading) {
        @autoreleasepool {
            CMSampleBufferRef sample = [output copyNextSampleBuffer];
            if (!sample) break;
            BOOL ok = mode == 2 ? sendAudio(sample) : sendFrame(sample,width,height);
            CFRelease(sample);
            if (!ok) return NO;
        }
    }
    return reader.status == AVAssetReaderStatusCompleted;
}

int ck_read_movie(int mode,int type,int64_t from,int64_t to,int speed,int width,int height,int rate) {
    @autoreleasepool {
        @try {
            return readMovie(mode,type,from,to,speed,width,height,rate) ? 0 : 1;
        } @catch (NSException *exception) {
            return 1;
        }
    }
}
