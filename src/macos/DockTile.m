#import <AppKit/AppKit.h>

@interface NoteXXDockTile : NSObject <NSDockTilePlugIn>
@property(nonatomic, strong) NSMenu *menu;
@end

@implementation NoteXXDockTile

- (void)setDockTile:(NSDockTile *)tile {
    self.menu = nil;
    if (!tile) return;

    self.menu = [[NSMenu alloc] init];
    for (NSString *mode in @[@"Light", @"Pro"]) {
        NSMenuItem *item = [self.menu addItemWithTitle:mode action:@selector(launch:) keyEquivalent:@""];
        item.target = self;
        item.representedObject = [@"--" stringByAppendingString:mode.lowercaseString];
    }
}

- (NSMenu *)dockMenu {
    return self.menu;
}

- (void)launch:(NSMenuItem *)sender {
    // The Dock hosts this bundle in another process. Launch the containing copy of NoteXX.
    NSURL *plugin = [NSBundle bundleForClass:self.class].bundleURL;
    NSURL *contents = plugin.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent;
    NSURL *app = contents.URLByDeletingLastPathComponent;
    NSWorkspaceOpenConfiguration *config = [NSWorkspaceOpenConfiguration configuration];
    config.arguments = @[sender.representedObject];
    [NSWorkspace.sharedWorkspace openApplicationAtURL:app configuration:config
        completionHandler:^(NSRunningApplication *application, NSError *error) {
            if (error) NSLog(@"NoteXX: %@", error.localizedDescription);
        }];
}

@end
