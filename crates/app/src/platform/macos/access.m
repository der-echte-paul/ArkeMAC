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

static NSTextField *label(NSView *view, NSString *text, NSRect bounds) {
    NSTextField *field = [NSTextField wrappingLabelWithString:text];
    field.frame = bounds;
    field.textColor = NSColor.secondaryLabelColor;
    [view addSubview:field];
    return field;
}

@implementation ArkeAccess
- (instancetype)initGerman:(BOOL)de {
    NSWindow *win = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 548, 478)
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
        @"Which folders would you like to use?", NSMakeRect(24, 423, 500, 33));
    title.font = [NSFont boldSystemFontOfSize:20];
    title.textColor = NSColor.labelColor;
    label(body, de ? @"Prüfen Sie nur die gewünschten Ordner. macOS fragt bei Bedarf nach Ihrer Erlaubnis. Sie können das später unter Einstellungen → Allgemein nachholen." :
        @"Check only the folders you want. macOS may ask for permission. You can return later in Settings → General.",
        NSMakeRect(24, 361, 500, 60));
    NSArray *names = de ? @[@"Schreibtisch", @"Dokumente", @"Downloads", @"Bilder", @"Musik", @"Filme"]
                        : @[@"Desktop", @"Documents", @"Downloads", @"Pictures", @"Music", @"Movies"];
    NSArray *symbols = @[@"desktopcomputer", @"doc", @"arrow.down.circle", @"photo", @"music.note", @"film"];
    for (NSUInteger i = 0; i < names.count; i++) {
        CGFloat y = 330 - 42 * i;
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
    label(body, de ? @"Die Prüfung zeigt nur, ob der Ordner jetzt lesbar ist. Freigaben ändern Sie unter „Datenschutz & Sicherheit“ → „Dateien und Ordner“." :
        @"The check shows whether the folder is readable now. Change permissions in Privacy & Security → Files and Folders.",
        NSMakeRect(24, 52, 500, 49)).font = [NSFont systemFontOfSize:12];
    NSButton *settings = [NSButton buttonWithTitle:de ? @"Systemeinstellungen öffnen" : @"Open System Settings"
        target:self action:@selector(settings:)];
    settings.frame = NSMakeRect(18, 14, 228, 32);
    [body addSubview:settings];
    NSButton *done = [NSButton buttonWithTitle:de ? @"Fertig" : @"Done" target:win action:@selector(performClose:)];
    done.frame = NSMakeRect(400, 14, 130, 32);
    done.keyEquivalent = @"\r";
    [body addSubview:done];
    [win center];
    return self;
}

- (void)settings:(id)sender {
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    if (![workspace openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders"]]) {
        [workspace openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security"]];
    }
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
