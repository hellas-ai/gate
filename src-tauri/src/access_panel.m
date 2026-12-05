#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <stdint.h>
#import <stdlib.h>
#import <string.h>
#import <sys/stat.h>

typedef void (*GatePanelCallback)(void *context, const char *path);

void hellas_gate_access_save_panel(void *context, GatePanelCallback complete) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSSavePanel *panel = [NSSavePanel savePanel];
        panel.title = @"Save device access";
        panel.nameFieldStringValue = @"hellas.access";
        panel.allowedContentTypes = @[[UTType typeWithFilenameExtension:@"access"]];
        panel.allowsOtherFileTypes = NO;
        [panel beginWithCompletionHandler:^(NSModalResponse result) {
            complete(context, result == NSModalResponseOK ? panel.URL.fileSystemRepresentation : NULL);
        }];
    });
}

@interface GateAccessPicker : NSObject <NSSharingServicePickerDelegate, NSSharingServiceDelegate>
@property(nonatomic, strong) NSSharingServicePicker *picker;
@property(nonatomic, copy) NSString *directory;
@end

// AppKit's delegate properties are weak. Keep the file and delegate alive
// until the chosen service finishes, or until the user dismisses the picker.
static GateAccessPicker *activePicker;

@implementation GateAccessPicker
- (void)finish {
    [[NSFileManager defaultManager] removeItemAtPath:self.directory error:NULL];
    activePicker = nil;
}

- (void)sharingServicePicker:(NSSharingServicePicker *)picker didChooseSharingService:(NSSharingService *)service {
    if (!service) [self finish];
}

- (id<NSSharingServiceDelegate>)sharingServicePicker:(NSSharingServicePicker *)picker
                                  delegateForSharingService:(NSSharingService *)service {
    return self;
}

- (void)sharingService:(NSSharingService *)service didShareItems:(NSArray *)items {
    [self finish];
}

- (void)sharingService:(NSSharingService *)service didFailToShareItems:(NSArray *)items error:(NSError *)error {
    [self finish];
}
@end

bool hellas_gate_share_access(void *window, const uint8_t *bytes, size_t length) {
    NSView *view = ((__bridge NSWindow *)window).contentView;
    if (!view || activePicker) return false;
    NSString *pattern = [NSTemporaryDirectory() stringByAppendingPathComponent:@"hellas-access-XXXXXX"];
    char *directoryPath = strdup(pattern.fileSystemRepresentation);
    if (!directoryPath) return false;
    if (!mkdtemp(directoryPath)) {
        free(directoryPath);
        return false;
    }
    NSString *directory = [[NSFileManager defaultManager]
        stringWithFileSystemRepresentation:directoryPath length:strlen(directoryPath)];
    free(directoryPath);
    NSString *path = [directory stringByAppendingPathComponent:@"hellas.access"];
    NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
    if (![data writeToFile:path options:NSDataWritingAtomic error:NULL] ||
        chmod(path.fileSystemRepresentation, S_IRUSR | S_IWUSR) != 0) {
        [[NSFileManager defaultManager] removeItemAtPath:directory error:NULL];
        return false;
    }

    GateAccessPicker *delegate = [GateAccessPicker new];
    delegate.directory = directory;
    delegate.picker = [[NSSharingServicePicker alloc] initWithItems:@[[NSURL fileURLWithPath:path]]];
    delegate.picker.delegate = delegate;
    activePicker = delegate;
    NSRect anchor = NSMakeRect(NSMidX(view.bounds), NSMidY(view.bounds), 1, 1);
    [delegate.picker showRelativeToRect:anchor ofView:view preferredEdge:NSRectEdgeMinY];
    return true;
}

bool hellas_gate_open_codex_page(const char *code) {
    if (code) {
        NSString *value = [NSString stringWithUTF8String:code];
        if (!value) return false;
        NSPasteboard *clipboard = NSPasteboard.generalPasteboard;
        [clipboard clearContents];
        if (![clipboard setString:value forType:NSPasteboardTypeString]) return false;
    }
    return [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:@"https://auth.openai.com/codex/device"]];
}
