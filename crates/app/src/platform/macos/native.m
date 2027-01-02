// AppKit and Quick Look entry points used by native.rs.
#import <AppKit/AppKit.h>
#import <Quartz/Quartz.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <objc/runtime.h>
#import <sys/mount.h>
#import <sys/resource.h>

// The dedicated cloud-items thread exits after this batch.
bool arke_disable_materialization(void) {
    return setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD,
                          IOPOL_MATERIALIZE_DATALESS_FILES_OFF) == 0;
}

bool arke_local_volume(const char *path) {
    struct statfs info;
    return statfs(path, &info) == 0 && (info.f_flags & MNT_LOCAL);
}

bool arke_read_only_volume(const char *path) {
    struct statfs info;
    return statfs(path, &info) == 0 && (info.f_flags & MNT_RDONLY);
}

// Keep drive checks on the cached mount table. Only the places worker needs
// the display name and eject capability, and only for local, browsable disks.
static bool visibleDisk(const struct statfs *disk) {
    const char *path = disk->f_mntonname;
    return (disk->f_flags & (MNT_LOCAL | MNT_DONTBROWSE)) == MNT_LOCAL &&
           (!strcmp(path, "/") || (!strncmp(path, "/Volumes/", 9) && !strchr(path + 9, '/')));
}

static uint64_t mountID(const struct statfs *disk) {
    uint64_t id;
    static_assert(sizeof(id) == sizeof(disk->f_fsid), "unexpected fsid size");
    memcpy(&id, &disk->f_fsid, sizeof(id));
    return id;
}

static bool ejectable(NSURL *url) {
    NSNumber *flag = nil;
    return [url getResourceValue:&flag forKey:NSURLVolumeIsEjectableKey error:nil] && flag.boolValue;
}

bool arke_local_mounts(bool details, void *context,
                       void (*visit)(void *, const char *, const char *, uint64_t, bool)) {
    @autoreleasepool {
        struct statfs *entries = NULL;
        int count = getmntinfo_r_np(&entries, MNT_NOWAIT);
        for (int i = 0; i < count; ++i) {
            const struct statfs *disk = &entries[i];
            if (!visibleDisk(disk)) continue;
            const char *path = disk->f_mntonname;
            NSString *name = nil;
            bool canEject = false;
            if (details) {
                NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:YES relativeToURL:nil];
                [url getResourceValue:&name forKey:NSURLVolumeLocalizedNameKey error:nil];
                if (!name.length) name = url.lastPathComponent;
                canEject = strcmp(path, "/") && ejectable(url);
            }
            visit(context, path, name.UTF8String ?: "", mountID(disk), canEject);
        }
        free(entries);
        return count > 0;
    }
}

// A mount directory can disappear or be reused between drawing the row and
// running the eject worker. Never eject a parent disk or a replacement.
bool arke_eject_volume(const char *path, uint64_t expected, char *message, size_t capacity) {
    @autoreleasepool {
        struct statfs disk;
        if (!strcmp(path, "/") || statfs(path, &disk) || !visibleDisk(&disk) ||
            strcmp(path, disk.f_mntonname) || mountID(&disk) != expected) return false;
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:YES relativeToURL:nil];
        if (!ejectable(url)) return false;
        NSError *error = nil;
        if ([NSWorkspace.sharedWorkspace unmountAndEjectDeviceAtURL:url error:&error]) return true;
        if (error) strlcpy(message, error.localizedDescription.UTF8String, capacity);
        return false;
    }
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

// Query Launch Services on the menu worker. Prefer the actual default over
// duplicate installations of the same bundle (e.g. on mounted disk images).
typedef void (*ArkeAppVisitor)(void *, const char *, const char *);

static void visitApp(NSURL *url, void *context, ArkeAppVisitor visit) {
    NSString *name = [NSFileManager.defaultManager displayNameAtPath:url.path];
    if ([name.pathExtension.lowercaseString isEqualToString:@"app"])
        name = name.stringByDeletingPathExtension;
    if (url.path.length && name.length)
        visit(context, url.path.UTF8String, name.UTF8String);
}

void arke_type_apps(const char *file, void *context, ArkeAppVisitor visit) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:file] isDirectory:NO];
        NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
        NSMutableOrderedSet<NSURL *> *apps = [NSMutableOrderedSet orderedSet];
        NSURL *preferred = [workspace URLForApplicationToOpenURL:url];
        if (preferred) [apps addObject:preferred];
        if (@available(macOS 12.0, *))
            [apps addObjectsFromArray:[workspace URLsForApplicationsToOpenURL:url]];
        NSMutableSet *seen = [NSMutableSet set];
        for (NSURL *app in apps) {
            if (!app.isFileURL || ![app checkResourceIsReachableAndReturnError:nil]) continue;
            NSString *key = [NSBundle bundleWithURL:app].bundleIdentifier ?: app.path;
            if ([seen containsObject:key] || [key isEqualToString:NSBundle.mainBundle.bundleIdentifier])
                continue;
            [seen addObject:key];
            visitApp(app, context, visit);
        }
    }
}

// Never offer a system-wide association for a generic or unknown type.
static UTType *fileType(NSURL *url) API_AVAILABLE(macos(12.0)) {
    UTType *type = nil;
    [url getResourceValue:&type forKey:NSURLContentTypeKey error:nil];
    if (!type || type.dynamic || [type isEqual:UTTypeData] || [type isEqual:UTTypeContent] ||
        [type isEqual:UTTypeItem] || [type conformsToType:UTTypeDirectory]) return nil;
    return type;
}

// Only the shell worker waits. AppKit can ask for consent on the main queue.
static BOOL setDefault(NSURL *choice, UTType *type) API_AVAILABLE(macos(12.0)) {
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    __block NSError *failure = nil;
    [NSWorkspace.sharedWorkspace setDefaultApplicationAtURL:choice toOpenContentType:type
        completionHandler:^(NSError *err) {
            failure = err;
            dispatch_semaphore_signal(done);
        }];
    dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
    if (!failure) return YES;
    if (![failure.domain isEqualToString:NSCocoaErrorDomain] || failure.code != NSUserCancelledError) {
        dispatch_async(dispatch_get_main_queue(), ^{ [NSApp presentError:failure]; });
    }
    return NO;
}

// Run on a worker, one request at a time. Restrict changes to the archive
// types advertised by this bundle, even if another app redefines an extension.
bool arke_archive_default(const char *extension, bool apply) {
    @autoreleasepool {
        if (@available(macOS 12.0, *)) {
            if (NSThread.isMainThread) return false;
            NSBundle *bundle = NSBundle.mainBundle;
            UTType *type = [UTType typeWithFilenameExtension:[NSString stringWithUTF8String:extension]];
            if (!type || type.dynamic) return false;
            NSArray *documents = [bundle objectForInfoDictionaryKey:@"CFBundleDocumentTypes"];
            for (NSDictionary *document in documents) {
                if (![document[@"LSItemContentTypes"] containsObject:type.identifier]) continue;
                NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
                NSURL *current = [workspace URLForApplicationToOpenContentType:type];
                if ([current.path isEqualToString:bundle.bundlePath]) return true;
                if (!apply || !setDefault(bundle.bundleURL, type)) return false;
                current = [workspace URLForApplicationToOpenContentType:type];
                return [current.path isEqualToString:bundle.bundlePath];
            }
        }
        return false;
    }
}

void arke_default_app(const char *file, void *context, ArkeAppVisitor visit) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:file] isDirectory:NO];
        NSURL *app = nil;
        if (@available(macOS 12.0, *)) {
            UTType *type = fileType(url);
            if (type) app = [NSWorkspace.sharedWorkspace URLForApplicationToOpenContentType:type];
        }
        if (!app) app = [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:url];
        if (app) visitApp(app, context, visit);
    }
}

bool arke_choose_app(const char *file, bool german, bool defaultOnly, void *context, ArkeAppVisitor visit) {
    @autoreleasepool {
        if (NSThread.isMainThread) return false;
        __block NSURL *selection = nil;
        __block BOOL always = NO;
        UTType *type = nil;
        NSString *label = nil;
        if (@available(macOS 12.0, *)) {
            NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:file] isDirectory:NO];
            type = fileType(url);
            if (type) {
                NSString *format = german ? @"Alle Dateien vom Typ „%@“ immer mit dieser App öffnen"
                                          : @"Always open all “%@” files with this app";
                label = [NSString stringWithFormat:format, type.localizedDescription ?: type.identifier];
            }
        }
        if (defaultOnly && !label) return false;
        void (^choose)(void) = ^{
            NSOpenPanel *panel = NSOpenPanel.openPanel;
            panel.directoryURL = [NSURL fileURLWithPath:@"/Applications" isDirectory:YES];
            panel.canChooseDirectories = NO;
            panel.treatsFilePackagesAsDirectories = NO;
            if (@available(macOS 11.0, *))
                panel.allowedContentTypes = @[UTTypeApplicationBundle];
            else
                panel.allowedFileTypes = @[@"app"];
            NSButton *check = nil;
            if (defaultOnly) {
                panel.message = label;
                panel.prompt = german ? @"Als Standard festlegen" : @"Set as Default";
            } else if (label) {
                check = [NSButton checkboxWithTitle:label target:nil action:nil];
                check.state = NSControlStateValueOff;
                [check sizeToFit];
                panel.accessoryView = check;
                panel.accessoryViewDisclosed = YES;
            }
            if ([panel runModal] == NSModalResponseOK) {
                selection = panel.URL;
                always = defaultOnly || check.state == NSControlStateValueOn;
            }
        };
        dispatch_sync(dispatch_get_main_queue(), choose);
        if (!selection) return true;
        if (@available(macOS 12.0, *)) {
            // Use the exact type shown before the user chose an app.
            if (always && !setDefault(selection, type)) return true;
        }
        if (!defaultOnly) visitApp(selection, context, visit);
        return true;
    }
}
