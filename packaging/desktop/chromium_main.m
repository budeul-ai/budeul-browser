// Browser process only. The pinned Chromium framework owns NSApplication and
// its event loop. Renderer and utility helpers retain their upstream executables.
#import <AppKit/AppKit.h>
#include <stdlib.h>

extern void AperitifCheckInitialized(void);
extern int ChromeMain(int argc, char **argv);

int main(int argc, char **argv) {
    AperitifCheckInitialized();
    @autoreleasepool {
        [NSNotificationCenter.defaultCenter
            addObserverForName:NSApplicationWillFinishLaunchingNotification
            object:nil queue:nil usingBlock:^(NSNotification *note) {
                NSApplication *browser = note.object;
                [browser setActivationPolicy:NSApplicationActivationPolicyAccessory];
            }];
    }
    exit(ChromeMain(argc, argv));
}
