// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

#import <AppKit/AppKit.h>
#import <NetFS/NetFS.h>
#import <sys/mount.h>

// Read the kernel's cached mount table, even when a server is asleep. The
// reentrant variant gives each concurrent places/drive check its own buffer.
void arke_smb_mounts(void *context, void (*visit)(void *, const char *, const char *)) {
    struct statfs *entries = NULL;
    int count = getmntinfo_r_np(&entries, MNT_NOWAIT);
    for (int i = 0; i < count; ++i) {
        struct statfs *entry = &entries[i];
        if (!strcmp(entry->f_fstypename, "smbfs") && !(entry->f_flags & MNT_DONTBROWSE)) {
            visit(context, entry->f_mntfromname, entry->f_mntonname);
        }
    }
    free(entries);
}

// Worker thread. NetAuth owns credentials and Keychain interaction. Let the
// system choose the mount point (two servers may export the same name).
int arke_smb_mount(const char *address, char *path, size_t capacity) {
    @autoreleasepool {
        NSURL *url = [NSURL URLWithString:[NSString stringWithUTF8String:address]];
        if (!url || ![url.scheme isEqualToString:@"smb"] || !url.host.length ||
            url.user || url.password) return EINVAL;
        NSMutableDictionary *options = [NSMutableDictionary dictionary];
        options[(__bridge NSString *)kNAUIOptionKey] = (__bridge NSString *)kNAUIOptionAllowUI;
        CFArrayRef points = NULL;
        int status = NetFSMountURLSync((__bridge CFURLRef)url, NULL, NULL, NULL,
                                      (__bridge CFMutableDictionaryRef)options, NULL, &points);
        NSArray *paths = CFBridgingRelease(points);
        NSString *first = paths.firstObject;
        if ((status == 0 || status == EEXIST) && [first isKindOfClass:NSString.class] &&
            first.isAbsolutePath) {
            return [first getFileSystemRepresentation:path maxLength:capacity] ? 0 : ENAMETOOLONG;
        }
        return status ?: ENOENT;
    }
}

// Called only on the disconnect worker. Never force an unmount or eject
// other volumes. The completion handler may need the main run loop.
bool arke_smb_unmount(const char *path, char *message, size_t capacity) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:YES relativeToURL:nil];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block NSError *failure = nil;
        [NSFileManager.defaultManager unmountVolumeAtURL:url options:NSFileManagerUnmountWithoutUI
                                      completionHandler:^(NSError *error) {
            failure = error;
            dispatch_semaphore_signal(done);
        }];
        dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
        if (!failure) return true;
        strlcpy(message, failure.localizedDescription.UTF8String, capacity);
        return false;
    }
}

// One process-lifetime subscription. A change only schedules a fresh snapshot.
void arke_watch_volumes(void (*changed)(void)) {
    NSNotificationCenter *center = NSWorkspace.sharedWorkspace.notificationCenter;
    for (NSString *name in @[NSWorkspaceDidMountNotification, NSWorkspaceDidUnmountNotification,
                             NSWorkspaceDidRenameVolumeNotification]) {
        [center addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *__unused note) {
            changed();
        }];
    }
}
