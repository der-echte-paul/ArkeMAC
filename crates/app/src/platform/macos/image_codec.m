// The same ImageIO sources as PhotoView. Never use Finder thumbnails for exports.
#import <AppKit/AppKit.h>
#import <ImageIO/ImageIO.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <unistd.h>

bool arke_image_extension(const char *ext) {
    @autoreleasepool {
        UTType *type = [UTType typeWithFilenameExtension:[NSString stringWithUTF8String:ext]];
        return [type conformsToType:UTTypeImage];
    }
}

// Keep aliases such as .heif while selecting the matching encoder. Do not
// let ImageIO choose a default type when a destination type is absent.
static NSString *codec(NSString *ext) {
    if ([ext isEqual:@"heif"] || [ext isEqual:@"heic"]) return @"public.heic";
    if ([ext isEqual:@"avif"]) return @"public.avif";
    UTType *type = [UTType typeWithFilenameExtension:ext];
    return [type conformsToType:UTTypeImage] ? type.identifier : nil;
}

bool arke_image_can_encode(const char *ext) {
    @autoreleasepool {
        NSString *type = codec([NSString stringWithUTF8String:ext]);
        NSArray *types = CFBridgingRelease(CGImageDestinationCopyTypeIdentifiers());
        return type && [types containsObject:type];
    }
}

static CGContextRef canvas(uint8_t *rgba, uint32_t w, uint32_t h) {
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef ctx = CGBitmapContextCreate(rgba,w,h,8,(size_t)w*4,space,
        kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    return ctx;
}

// The caller allocates only after checking the dimensions. Verify them again
// before drawing in case the source changed between the two calls.
static bool bounds(uint32_t info[3], uint8_t *rgba, uint32_t w, uint32_t h, uint32_t orientation) {
    if (!w || !h) return false;
    if (rgba) return w == info[0] && h == info[1] && orientation == info[2];
    info[0]=w; info[1]=h; info[2]=orientation;
    return true;
}

bool arke_image_read(const char *path, uint32_t info[3], uint8_t *rgba) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        NSDictionary *opts = @{(__bridge NSString *)kCGImageSourceShouldCache:@NO};
        CGImageSourceRef src = CGImageSourceCreateWithURL((__bridge CFURLRef)url,(__bridge CFDictionaryRef)opts);
        if (!src) return false;
        size_t index = CGImageSourceGetPrimaryImageIndex(src);
        NSDictionary *props = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(src,index,NULL));
        uint32_t w = [props[(__bridge NSString *)kCGImagePropertyPixelWidth] unsignedIntValue];
        uint32_t h = [props[(__bridge NSString *)kCGImagePropertyPixelHeight] unsignedIntValue];
        uint32_t orientation = [props[(__bridge NSString *)kCGImagePropertyOrientation] unsignedIntValue];
        NSString *type = (__bridge NSString *)CGImageSourceGetType(src);
        NSString *expected = codec(url.pathExtension.lowercaseString);
        // ImageIO reports public.heif for the very same HEVC file under
        // .heif. Rust has already checked the file's actual HEVC brand.
        bool same = [type isEqual:expected] ||
            ([type isEqual:@"public.heif"] && [expected isEqual:@"public.heic"]);
        bool ok = same && bounds(info,rgba,w,h,orientation ?: 1);
        if (ok && rgba) {
            CGImageRef image = CGImageSourceCreateImageAtIndex(src,index,(__bridge CFDictionaryRef)opts);
            ok = image && CGImageGetWidth(image)==w && CGImageGetHeight(image)==h;
            if (ok) {
                CGContextRef ctx = canvas(rgba,w,h);
                if (ctx) {
                    CGContextSetBlendMode(ctx,kCGBlendModeCopy);
                    CGContextDrawImage(ctx,CGRectMake(0,0,w,h),image);
                    CGContextRelease(ctx);
                } else ok = false;
            }
            if (image) CGImageRelease(image);
        }
        CFRelease(src);
        return ok;
    }
}

bool arke_image_encode(int fd, const char *ext, const uint8_t *rgba, uint32_t w, uint32_t h) {
    @autoreleasepool {
        NSString *type = codec([NSString stringWithUTF8String:ext]);
        if (!type) return false;
        size_t size = (size_t)w*h*4;
        bool opaque = true;
        for (size_t i=3;i<size;i+=4) if (rgba[i]!=255) { opaque=false; break; }
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGDataProviderRef data = CGDataProviderCreateWithData(NULL,rgba,size,NULL);
        CGImageRef image = CGImageCreate(w,h,8,32,(size_t)w*4,space,
            kCGBitmapByteOrder32Big | (opaque ? kCGImageAlphaNoneSkipLast : kCGImageAlphaLast),
            data,NULL,false,kCGRenderingIntentDefault);
        CGColorSpaceRelease(space);
        CGDataProviderRelease(data);
        if (!image) return false;
        NSMutableData *out = [NSMutableData data];
        CGImageDestinationRef dest = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)out,(__bridge CFStringRef)type,1,NULL);
        bool ok = false;
        if (dest) {
            NSDictionary *props = @{(__bridge NSString *)kCGImageDestinationLossyCompressionQuality:@0.9};
            CGImageDestinationAddImage(dest,image,(__bridge CFDictionaryRef)props);
            ok = CGImageDestinationFinalize(dest);
            CFRelease(dest);
        }
        CGImageRelease(image);
        if (!ok || !out.length) return false;
        for (size_t offset=0;offset<out.length;) {
            ssize_t n=write(fd,(const uint8_t *)out.bytes+offset,out.length-offset);
            if (n<0 && errno==EINTR) continue;
            if (n<=0) return false;
            offset+=(size_t)n;
        }
        return true;
    }
}
