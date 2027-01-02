// Hosted macOS test runner only. Nothing here links into the distributed app.
// CoreGraphics virtual display selectors are undocumented and may disappear.
// See https://chromium.googlesource.com/chromium/src/+/HEAD/ui/display/mac/test/virtual_display_util_mac.mm
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <dispatch/dispatch.h>
#include <unistd.h>

@protocol ScreenDescriptor
- (void)setDispatchQueue:(id)queue;
@end
@protocol ScreenMode
- (id)initWithWidth:(unsigned)width height:(unsigned)height refreshRate:(double)hz;
@end
@protocol ScreenDevice
- (id)initWithDescriptor:(id)descriptor;
- (BOOL)applySettings:(id)settings;
@end

static unsigned displays(void) {
    CGDirectDisplayID ids[16];
    uint32_t n = 0;
    if (CGGetActiveDisplayList(16, ids, &n) != kCGErrorSuccess) return 0;
    unsigned count = 0;
    for (uint32_t i = 0; i < n; i++) {
        if (!CGDisplayIsInMirrorSet(ids[i])) count++;
    }
    return count;
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        if (argc != 2 || !getenv("GITHUB_ACTIONS")) return 2;
        NSMutableArray *devices = [NSMutableArray array];
        for (unsigned index = 0; index < 2 && displays() < 2; index++) {
            id descriptor = [NSClassFromString(@"CGVirtualDisplayDescriptor") new];
            if (!descriptor) return 3;
            [(id<ScreenDescriptor>)descriptor setDispatchQueue:dispatch_get_main_queue()];
            [descriptor setValue:[NSString stringWithFormat:@"CheKakObs CI %u", index] forKey:@"name"];
            [descriptor setValue:@(1920) forKey:@"maxPixelsWide"];
            [descriptor setValue:@(1080) forKey:@"maxPixelsHigh"];
            [descriptor setValue:@(4231) forKey:@"vendorID"];
            [descriptor setValue:@(1024 + index) forKey:@"productID"];
            [descriptor setValue:@(401 + index) forKey:@"serialNumber"];
            [descriptor setValue:[NSValue valueWithSize:NSMakeSize(508, 286)] forKey:@"sizeInMillimeters"];
            id<ScreenDevice> device = [(id<ScreenDevice>)[NSClassFromString(@"CGVirtualDisplay") alloc]
                initWithDescriptor:descriptor];
            id mode = [(id<ScreenMode>)[NSClassFromString(@"CGVirtualDisplayMode") alloc]
                initWithWidth:1920 height:1080 refreshRate:60.0];
            id settings = [NSClassFromString(@"CGVirtualDisplaySettings") new];
            if (!device || !mode || !settings) return 4;
            [settings setValue:@[mode] forKey:@"modes"];
            if (![device applySettings:settings]) return 5;
            [devices addObject:device];
            [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:2]];
        }
        NSLog(@"%u independent displays, %lu temporary", displays(), (unsigned long)devices.count);
        if (displays() < 2) return 6;
        NSString *ready = [NSString stringWithUTF8String:argv[1]];
        if (![@"ready" writeToFile:ready atomically:YES encoding:NSUTF8StringEncoding error:nil]) return 7;
        while (getppid() > 1 && displays() >= 2) {
            @autoreleasepool {
                [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1]];
            }
        }
        [devices removeAllObjects];
    }
    return 0;
}
