// The system's per-user Trash directories. Never create a bin just to list it.
#import <Foundation/Foundation.h>
#import <sys/mount.h>
#import <sys/stat.h>
#import <sys/attr.h>
#import <fcntl.h>
#import <removefile.h>
#import <unistd.h>

void arke_trash_roots(void *context, void (*visit)(void *, const char *)) {
    @autoreleasepool {
        NSURL *home = [NSFileManager.defaultManager URLForDirectory:NSTrashDirectory
            inDomain:NSUserDomainMask appropriateForURL:nil create:NO error:nil];
        if (!home.fileSystemRepresentation) return;
        visit(context, home.fileSystemRepresentation);
        // Only local, browsable volumes. Don't wake network shares to check for a bin.
        struct statfs *entries = NULL;
        int count = getmntinfo_r_np(&entries, MNT_NOWAIT);
        for (int i = 0; i < count; ++i) {
            struct statfs *volume = &entries[i];
            if ((volume->f_flags & (MNT_LOCAL | MNT_DONTBROWSE)) != MNT_LOCAL ||
                strncmp(volume->f_mntonname, "/Volumes/", 9)) continue;
            char path[PATH_MAX];
            int len = snprintf(path, sizeof(path), "%s/.Trashes/%u", volume->f_mntonname, geteuid());
            if (len > 0 && len < PATH_MAX) visit(context, path);
        }
        free(entries);
    }
}

// Read the date of entry into this directory, not the file's modification date.
int64_t arke_trash_added(const char *path) {
    struct attrlist attrs = { .bitmapcount = ATTR_BIT_MAP_COUNT, .commonattr = ATTR_CMN_ADDEDTIME };
    struct __attribute__((packed, aligned(4))) {
        uint32_t length;
        struct timespec time;
    } data = {0};
    if (getattrlist(path, &attrs, &data, sizeof(data), FSOPT_NOFOLLOW) != 0) return 0;
    return data.time.tv_sec;
}

// Open the bin itself, rejecting symlinks in any path component. Work relative
// to this descriptor so a renamed volume or bin cannot redirect a deletion.
int arke_trash_remove(const char *root, const char *name, uint64_t dev, uint64_t ino) {
    if (!name[0] || strchr(name, '/') || !strcmp(name, ".") || !strcmp(name, "..")) return EINVAL;
    int fd = open(root, O_RDONLY | O_CLOEXEC | O_DIRECTORY | O_NOFOLLOW_ANY);
    if (fd < 0) return errno;
    struct stat folder, item;
    int result = 0;
    if (fstat(fd, &folder) || fstatat(fd, name, &item, AT_SYMLINK_NOFOLLOW)) {
        result = errno;
    } else if (item.st_dev != folder.st_dev || (uint64_t)item.st_dev != dev || item.st_ino != ino) {
        result = ESTALE;
    } else if (S_ISDIR(item.st_mode) ? removefileat(fd, name, NULL, REMOVEFILE_RECURSIVE)
                                     : unlinkat(fd, name, 0)) {
        result = errno;
    }
    close(fd);
    return result;
}
