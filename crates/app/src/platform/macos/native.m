// AppKit and Quick Look entry points used by native.rs.
#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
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
