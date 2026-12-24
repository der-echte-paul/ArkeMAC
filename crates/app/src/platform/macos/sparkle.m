// The controller owns Sparkle's scheduler and its standard macOS dialogs.
// GPUI starts it and accesses its preferences only on the main thread.
#import <AppKit/AppKit.h>
#import <Sparkle/Sparkle.h>

static SPUStandardUpdaterController *controller;

void arke_sparkle_start(bool german) {
    if (controller != nil) return;
    controller = [[SPUStandardUpdaterController alloc] initWithStartingUpdater:YES
                                                            updaterDelegate:nil
                                                         userDriverDelegate:nil];

    NSMenu *bar = NSApp.mainMenu ?: [[NSMenu alloc] initWithTitle:@""];
    NSMenu *menu = bar.itemArray.firstObject.submenu;
    if (menu == nil) {
        menu = [[NSMenu alloc] initWithTitle:@"Arke"];
        [bar insertItemWithTitle:@"Arke" action:nil keyEquivalent:@"" atIndex:0].submenu = menu;
        [menu addItemWithTitle:german ? @"Arke beenden" : @"Quit Arke"
                        action:@selector(terminate:) keyEquivalent:@"q"];
        NSApp.mainMenu = bar;
    }
    NSMenuItem *check = [menu insertItemWithTitle:german ? @"Nach Updates suchen…" : @"Check for Updates…"
                                           action:@selector(checkForUpdates:)
                                    keyEquivalent:@"" atIndex:0];
    check.target = controller;
    [menu insertItem:NSMenuItem.separatorItem atIndex:1];
}

bool arke_sparkle_started(void) {
    return controller != nil;
}

void arke_sparkle_check(void) {
    if (controller.updater.canCheckForUpdates) [controller checkForUpdates:nil];
}

bool arke_sparkle_automatic(void) {
    return controller.updater.automaticallyChecksForUpdates &&
           controller.updater.automaticallyDownloadsUpdates;
}

void arke_sparkle_set_automatic(bool enabled) {
    controller.updater.automaticallyDownloadsUpdates = enabled;
    controller.updater.automaticallyChecksForUpdates = enabled;
}
