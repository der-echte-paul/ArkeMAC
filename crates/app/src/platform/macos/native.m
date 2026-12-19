// AppKit and Quick Look entry points used by native.rs.
#import <AppKit/AppKit.h>
#import <Quartz/Quartz.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <objc/runtime.h>
#import <sys/mount.h>

bool arke_local_volume(const char *path) {
    struct statfs info;
    return statfs(path, &info) == 0 && (info.f_flags & MNT_LOCAL);
}

// Called by Arke's serial icon worker, never during layout. Copy the bitmap
// immediately, without changing the size of the shared NSWorkspace image.
bool arke_icon(const char *name, bool byType, uint32_t side, uint8_t *pixels) {
    @autoreleasepool {
        NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
        NSString *value = [NSString stringWithUTF8String:name];
        NSImage *icon = nil;
        if (byType) {
            if (@available(macOS 11.0, *)) {
                UTType *type = [UTType typeWithFilenameExtension:value];
                icon = [workspace iconForContentType:type ?: UTTypeData];
            }
        } else {
            icon = [workspace iconForFile:value];
        }
        NSRect rect = NSMakeRect(0, 0, side, side);
        CGImageRef image = [icon CGImageForProposedRect:&rect context:nil hints:nil];
        if (!image) return false;
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef context = CGBitmapContextCreate(pixels, side, side, 8, side * 4, space,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
        CGColorSpaceRelease(space);
        if (!context) return false;
        CGContextSetInterpolationQuality(context, kCGInterpolationHigh);
        CGContextDrawImage(context, CGRectMake(0, 0, side, side), image);
        CGContextRelease(context);
        return true;
    }
}

// QLPreviewPanel selects its controller from the main window's responder chain.
// The window retains this responder; the shared panel holds its data source weakly.
@interface ArkePreview : NSResponder <QLPreviewPanelDataSource, QLPreviewPanelDelegate>
@property(nonatomic, copy) NSArray<NSURL *> *items;
@end

@implementation ArkePreview
- (BOOL)acceptsPreviewPanelControl:(QLPreviewPanel *)panel {
    return self.items.count > 0;
}
- (void)beginPreviewPanelControl:(QLPreviewPanel *)panel {
    panel.dataSource = self;
    panel.delegate = self;
}
- (void)endPreviewPanelControl:(QLPreviewPanel *)panel {
    panel.delegate = nil;
    panel.dataSource = nil;
    self.items = nil;
}
- (NSInteger)numberOfPreviewItemsInPreviewPanel:(QLPreviewPanel *)panel {
    return self.items.count;
}
- (id<QLPreviewItem>)previewPanel:(QLPreviewPanel *)panel previewItemAtIndex:(NSInteger)i {
    return (NSUInteger)i < self.items.count ? self.items[i] : nil;
}
- (BOOL)previewPanel:(QLPreviewPanel *)panel handleEvent:(NSEvent *)event {
    if (event.type != NSEventTypeKeyDown || (event.keyCode != 49 && event.keyCode != 53))
        return NO;
    if (!event.isARepeat) [panel orderOut:nil];
    return YES;
}
@end

bool arke_preview(const char *const *paths, size_t count) {
    if (!NSThread.isMainThread || !NSApp.mainWindow || !count) return false;
    QLPreviewPanel *panel = QLPreviewPanel.sharedPreviewPanel;
    if (!panel) return false;
    if (panel.visible) {
        [panel orderOut:nil];
        return true;
    }
    NSMutableArray *items = [NSMutableArray arrayWithCapacity:count];
    for (size_t i = 0; i < count; ++i) {
        NSString *path = [NSString stringWithUTF8String:paths[i]];
        if (!path.isAbsolutePath) return false;
        [items addObject:[NSURL fileURLWithPath:path isDirectory:NO]];
    }
    NSWindow *owner = NSApp.mainWindow;
    static char key;
    ArkePreview *controller = objc_getAssociatedObject(owner, &key);
    if (!controller) {
        controller = [ArkePreview new];
        controller.nextResponder = owner.nextResponder;
        owner.nextResponder = controller;
        objc_setAssociatedObject(owner, &key, controller, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    controller.items = items;
    // AppKit doesn't select a controller until the panel is shown.
    [panel makeKeyAndOrderFront:nil];
    if (panel.currentController != controller) {
        [panel orderOut:nil];
        return false;
    }
    [panel reloadData];
    panel.currentPreviewItemIndex = 0;
    return true;
}

// Foundation applies the user's regional field order and 12/24-hour preference.
// Cache the immutable formatters instead of creating one for every file row.
bool arke_date(int64_t seconds, uint8_t part, char *out, size_t capacity) {
    @autoreleasepool {
        static NSArray<NSDateFormatter *> *formats;
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            NSMutableArray *items = [NSMutableArray array];
            for (NSString *pattern in @[@"yMMddjm", @"jm", @"yMMdd", @"MMdd"]) {
                NSDateFormatter *formatter = [[NSDateFormatter alloc] init];
                formatter.locale = NSLocale.autoupdatingCurrentLocale;
                [formatter setLocalizedDateFormatFromTemplate:pattern];
                [items addObject:formatter];
            }
            formats = [items copy];
        });
        if (part >= formats.count) return false;
        NSDate *date = [NSDate dateWithTimeIntervalSince1970:seconds];
        return [[formats[part] stringFromDate:date] getCString:out maxLength:capacity encoding:NSUTF8StringEncoding];
    }
}
