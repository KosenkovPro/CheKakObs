// App-local shortcut for the WebKit child. Resolve the host at key-down
// because docking moves the existing view to a different NSWindow.
#import <AppKit/AppKit.h>
#include <stdbool.h>

typedef bool (*CKFindAction)(const void *);

void *ck_web_find_install(const void *view, CKFindAction action, const void *context) {
    if (![NSThread isMainThread] || !view || !action || !context) return NULL;
    __weak NSView *child = (__bridge NSView *)view;
    id monitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskKeyDown
        handler:^NSEvent *(NSEvent *event) {
            const NSEventModifierFlags mask = NSEventModifierFlagCommand |
                NSEventModifierFlagShift | NSEventModifierFlagControl | NSEventModifierFlagOption;
            // Physical F, including the Russian layout.
            if (event.keyCode != 3 || (event.modifierFlags & mask) != NSEventModifierFlagCommand)
                return event;
            NSView *target = child;
            NSWindow *host = target.window;
            if (!host.isKeyWindow || event.window != host || target.isHiddenOrHasHiddenAncestor)
                return event;
            NSResponder *responder = host.firstResponder;
            if (responder != target && (![responder isKindOfClass:[NSView class]] ||
                ![(NSView *)responder isDescendantOf:target])) return event;
            return event.isARepeat || action(context) ? nil : event;
        }];
    return (__bridge_retained void *)monitor;
}

void ck_web_find_remove(void *token) {
    if (token) [NSEvent removeMonitor:(__bridge_transfer id)token];
}
