#import <AppKit/AppKit.h>
#import <dispatch/dispatch.h>
#include <pthread.h>
#include <stdbool.h>

extern void deadlib_selected_path(void *result, const char *path);

typedef struct {
    const void *title;
    size_t length;
    void *result;
    NSInteger response;
} FolderRequest;

static NSInteger chooseFolder(const void *title, size_t length, void *result) {
    @autoreleasepool {
        NSOpenPanel *panel = [NSOpenPanel openPanel];
        panel.title = [[NSString alloc] initWithBytes:title
                                               length:length
                                             encoding:NSUTF8StringEncoding];
        panel.canChooseFiles = NO;
        panel.canChooseDirectories = YES;
        panel.allowsMultipleSelection = NO;
        panel.canCreateDirectories = YES;
        NSInteger response = [panel runModal];
        if (response == NSModalResponseOK) {
            NSURL *url = panel.URL;
            // A missing URL leaves the output untouched. A non-file URL
            // produces a callback with a null path, preserving both errors.
            if (url)
                deadlib_selected_path(result, url.isFileURL ? url.fileSystemRepresentation : NULL);
        }
        return response;
    }
}

static void openFolder(void *context) {
    FolderRequest *request = context;
    request->response = chooseFolder(request->title, request->length, request->result);
}

NSInteger deadlib_pick_folder(const void *title, size_t length, void *result) {
    // Synchronous dispatch keeps both Rust borrows and this request alive.
    // Dispatching back to the main queue from the main thread would deadlock.
    if (pthread_main_np() == 1)
        return chooseFolder(title, length, result);
    FolderRequest request = {title, length, result, 0};
    dispatch_sync_f(dispatch_get_main_queue(), &request, openFolder);
    return request.response;
}

bool deadlib_set_app_icon(const void *path, size_t length) {
    NSApplication *app = [NSApplication sharedApplication];
    NSString *name = [[NSString alloc] initWithBytes:path length:length encoding:NSUTF8StringEncoding];
    NSImage *image = [[NSImage alloc] initWithContentsOfFile:name];
    if (!image)
        return false;
    app.applicationIconImage = image;
    return true;
}
