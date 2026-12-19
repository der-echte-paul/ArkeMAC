// A modeless assistant. Merely showing it must never enumerate a directory.
#import <AppKit/AppKit.h>
#import <dirent.h>
#import <errno.h>

@interface ArkeAccess : NSWindowController
@property BOOL german;
@property NSMutableArray<NSTextField *> *results;
@property NSMutableArray<NSButton *> *checks;
@end

static const NSSearchPathDirectory folders[] = {
    NSDesktopDirectory, NSDocumentDirectory, NSDownloadsDirectory,
    NSPicturesDirectory, NSMusicDirectory, NSMoviesDirectory
};

// A snapshot, not an authorization token. Reading one never touches the folder.
static NSString *resultKey(size_t index) {
    return [NSString stringWithFormat:@"ArkeFolderCheck-%lu", (unsigned long)folders[index]];
}

void arke_record_folder(size_t index, int error) {
    if (index >= sizeof(folders) / sizeof(*folders)) return;
    [NSUserDefaults.standardUserDefaults setObject:@{
        @"error": @(error), @"time": @((uint64_t)NSDate.date.timeIntervalSince1970)
    } forKey:resultKey(index)];
}

uint64_t arke_last_folder_check(size_t index, int *error) {
    if (index >= sizeof(folders) / sizeof(*folders)) return 0;
    NSDictionary *snapshot = [NSUserDefaults.standardUserDefaults dictionaryForKey:resultKey(index)];
    *error = [snapshot[@"error"] intValue];
    return [snapshot[@"time"] unsignedLongLongValue];
}

int arke_check_folder(size_t index) {
    if (index >= sizeof(folders) / sizeof(*folders)) return EINVAL;
    @autoreleasepool {
        NSURL *url = [NSFileManager.defaultManager URLsForDirectory:folders[index]
            inDomains:NSUserDomainMask].firstObject;
        // Do not create missing folders, request write access or retain any names.
        DIR *dir = url ? opendir(url.fileSystemRepresentation) : NULL;
        int error = url ? errno : ENOENT;
        if (dir) {
            errno = 0;
            error = readdir(dir) ? 0 : errno;
            closedir(dir);
        }
        arke_record_folder(index, error);
        return error;
    }
}

static NSTextField *label(NSView *view, NSString *text, NSRect bounds) {
    NSTextField *field = [NSTextField wrappingLabelWithString:text];
    field.frame = bounds;
    field.textColor = NSColor.secondaryLabelColor;
    [view addSubview:field];
    return field;
}

// Only navigate to the pane. macOS owns the grant and any authentication.
void arke_open_privacy(bool full) {
    NSString *pane = full ? @"Privacy_AllFiles" : @"Privacy_FilesAndFolders";
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    NSString *base = @"x-apple.systempreferences:com.apple.preference.security";
    NSURL *url = [NSURL URLWithString:[base stringByAppendingFormat:@"?%@", pane]];
    if (![workspace openURL:url]) {
        [workspace openURL:[NSURL URLWithString:base]];
    }
}

@implementation ArkeAccess
- (instancetype)initGerman:(BOOL)de {
    NSWindow *win = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 548, 558)
        styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
        backing:NSBackingStoreBuffered defer:NO];
    self = [super initWithWindow:win];
    if (!self) return nil;
    self.german = de;
    self.results = [NSMutableArray array];
    self.checks = [NSMutableArray array];
    win.title = de ? @"Arke – Ordnerzugriff" : @"Arke – Folder access";
    win.releasedWhenClosed = NO;
    NSView *body = win.contentView;
    NSTextField *title = label(body, de ? @"Welche Ordner möchten Sie nutzen?" :
        @"Which folders would you like to use?", NSMakeRect(24, 503, 500, 33));
    title.font = [NSFont boldSystemFontOfSize:20];
    title.textColor = NSColor.labelColor;
    label(body, de ? @"Prüfen Sie nur die gewünschten Ordner. macOS fragt bei Bedarf nach Ihrer Erlaubnis. Sie können das später unter Einstellungen → Berechtigungen nachholen." :
        @"Check only the folders you want. macOS may ask for permission. You can return later in Settings → Permissions.",
        NSMakeRect(24, 441, 500, 60));
    NSArray *names = de ? @[@"Schreibtisch", @"Dokumente", @"Downloads", @"Bilder", @"Musik", @"Filme"]
                        : @[@"Desktop", @"Documents", @"Downloads", @"Pictures", @"Music", @"Movies"];
    NSArray *symbols = @[@"desktopcomputer", @"doc", @"arrow.down.circle", @"photo", @"music.note", @"film"];
    for (NSUInteger i = 0; i < names.count; i++) {
        CGFloat y = 410 - 42 * i;
        NSBox *line = [[NSBox alloc] initWithFrame:NSMakeRect(24, y + 34, 500, 1)];
        line.boxType = NSBoxSeparator;
        [body addSubview:line];
        if (@available(macOS 11.0, *)) {
            NSImageView *icon = [[NSImageView alloc] initWithFrame:NSMakeRect(26, y + 3, 21, 21)];
            icon.image = [NSImage imageWithSystemSymbolName:symbols[i] accessibilityDescription:nil];
            icon.contentTintColor = NSColor.controlAccentColor;
            [body addSubview:icon];
        }
        label(body, names[i], NSMakeRect(59, y + 2, 146, 21)).textColor = NSColor.labelColor;
        [self.results addObject:label(body, de ? @"Nicht geprüft" : @"Not checked",
                                      NSMakeRect(216, y + 2, 180, 21))];
        NSButton *button = [NSButton buttonWithTitle:de ? @"Prüfen" : @"Check"
            target:self action:@selector(check:)];
        button.tag = i;
        button.frame = NSMakeRect(400, y - 3, 130, 32);
        button.accessibilityLabel = [NSString stringWithFormat:@"%@ – %@", names[i], button.title];
        [self.checks addObject:button];
        [body addSubview:button];
    }
    NSBox *divider = [[NSBox alloc] initWithFrame:NSMakeRect(24, 190, 500, 1)];
    divider.boxType = NSBoxSeparator;
    [body addSubview:divider];
    label(body, de ? @"Die Prüfung zeigt den aktuellen Lesezugriff. Einzelne Freigaben können Sie unter „Dateien und Ordner“ ändern." :
        @"Checks show current read access. Change individual permissions in Files and Folders.",
        NSMakeRect(24, 145, 500, 38)).font = [NSFont systemFontOfSize:12];

    NSTextField *heading = label(body, de ? @"Optionaler Festplattenvollzugriff" : @"Optional Full Disk Access",
        NSMakeRect(24, 116, 500, 22));
    heading.font = [NSFont boldSystemFontOfSize:13];
    heading.textColor = NSColor.labelColor;
    label(body, de ? @"Damit kann Arke auch sensible Daten anderer Apps wie Mail und Nachrichten lesen. Aktivieren Sie Arke bei Bedarf in den Systemeinstellungen. Fehlt Arke in der Liste, fügen Sie die App aus „Programme“ mit + hinzu." :
        @"This also lets Arke read sensitive data from apps such as Mail and Messages. To allow it, enable Arke in System Settings. If missing, use + to add Arke from Applications.",
        NSMakeRect(24, 50, 500, 64)).font = [NSFont systemFontOfSize:12];

    NSButton *settings = [NSButton buttonWithTitle:de ? @"Dateien und Ordner …" : @"Files and Folders…"
        target:self action:@selector(settings:)];
    settings.frame = NSMakeRect(18, 14, 180, 32);
    [body addSubview:settings];
    NSButton *full = [NSButton buttonWithTitle:de ? @"Festplattenvollzugriff …" : @"Full Disk Access…"
        target:self action:@selector(fullDiskAccess:)];
    full.frame = NSMakeRect(198, 14, 196, 32);
    [body addSubview:full];
    NSButton *done = [NSButton buttonWithTitle:de ? @"Fertig" : @"Done" target:win action:@selector(performClose:)];
    done.frame = NSMakeRect(400, 14, 130, 32);
    done.keyEquivalent = @"\r";
    [body addSubview:done];
    [win center];
    return self;
}

- (void)settings:(id)sender {
    arke_open_privacy(false);
}

- (void)fullDiskAccess:(id)sender {
    arke_open_privacy(true);
}

- (void)check:(NSButton *)sender {
    NSInteger index = sender.tag;
    NSTextField *status = self.results[index];
    BOOL de = self.german;
    status.stringValue = de ? @"Prüfung läuft …" : @"Checking…";
    status.textColor = NSColor.secondaryLabelColor;
    for (NSButton *button in self.checks) button.enabled = NO;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            int error = arke_check_folder(index);
            dispatch_async(dispatch_get_main_queue(), ^{
                if (!error) {
                    status.stringValue = de ? @"Lesbar" : @"Readable";
                    status.textColor = NSColor.systemGreenColor;
                } else if (error == ENOENT) {
                    status.stringValue = de ? @"Nicht gefunden" : @"Not found";
                } else {
                    status.stringValue = de ? @"Kein Lesezugriff" : @"Cannot read";
                    status.textColor = NSColor.systemOrangeColor;
                }
                for (NSButton *button in self.checks) button.enabled = YES;
            });
        }
    });
}
@end

void arke_folder_access(bool automatic, bool german) {
    dispatch_async(dispatch_get_main_queue(), ^{
        static ArkeAccess *assistant;
        NSString *key = @"ArkeFolderAccessShown";
        NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
        if (automatic && [defaults boolForKey:key]) return;
        if (!assistant.window.isVisible) assistant = [[ArkeAccess alloc] initGerman:german];
        [assistant showWindow:nil];
        if (assistant.window.isVisible) [defaults setBool:YES forKey:key];
    });
}
