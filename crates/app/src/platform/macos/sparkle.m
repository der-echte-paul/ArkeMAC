// The controller owns Sparkle's scheduler and its standard macOS dialogs.
// GPUI starts it and accesses its preferences only on the main thread.
#import <AppKit/AppKit.h>
#import <Sparkle/Sparkle.h>

static SPUStandardUpdaterController *controller;

// GPUI replaces the menu when the language or a shortcut changes.
// Keep the controller and its current update session across those rebuilds.
void arke_sparkle_install_menu_item(bool german) {
    if (controller == nil) {
        controller = [[SPUStandardUpdaterController alloc] initWithStartingUpdater:YES
                                                                updaterDelegate:nil
                                                             userDriverDelegate:nil];
    }
    NSMenu *menu = NSApp.mainMenu.itemArray.firstObject.submenu;
    NSMenuItem *check = [menu insertItemWithTitle:german ? @"Nach Updates suchen…" : @"Check for Updates…"
                                           action:@selector(checkForUpdates:)
                                    keyEquivalent:@"" atIndex:1];
    check.target = controller;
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
