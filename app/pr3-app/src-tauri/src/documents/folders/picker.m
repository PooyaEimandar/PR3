#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <objc/runtime.h>
typedef void (*Selection)(void *,const char *,const char *,const char *);
@interface PR3FolderPicker : NSObject <UIDocumentPickerDelegate, UIAdaptivePresentationControllerDelegate>
@property(nonatomic) Selection callback;
@property(nonatomic) void *context;
@end
@implementation PR3FolderPicker
- (void)finish:(NSString *)token label:(NSString *)label error:(NSString *)error {
    Selection callback=self.callback;
    self.callback=NULL;
    if (callback) callback(self.context,token.UTF8String,label.UTF8String,error.UTF8String);
}
- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    NSURL *url=urls.firstObject;
    if (!url || ![url startAccessingSecurityScopedResource]) {
        [self finish:nil label:nil error:@"Folder permission was unavailable"]; return;
    }
    NSError *error=nil;
    NSData *bookmark=[url bookmarkDataWithOptions:NSURLBookmarkCreationMinimalBookmark includingResourceValuesForKeys:nil relativeToURL:nil error:&error];
    [url stopAccessingSecurityScopedResource];
    [self finish:[bookmark base64EncodedStringWithOptions:0] label:url.lastPathComponent error:bookmark?nil:(error.localizedDescription?:@"Could not retain folder access")];
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)picker { [self finish:nil label:nil error:nil]; }
- (void)presentationControllerDidDismiss:(UIPresentationController *)controller { [self finish:nil label:nil error:nil]; }
@end
void pr3_pick_folder(void *controller,void *context,Selection callback) {
    UIViewController *vc=(__bridge UIViewController *)controller;
    if (!vc || vc.presentedViewController) { callback(context,NULL,NULL,"Close the current sheet and select a folder again"); return; }
    UIDocumentPickerViewController *picker=[[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[UTTypeFolder] asCopy:NO];
    PR3FolderPicker *delegate=[PR3FolderPicker new];
    delegate.context=context; delegate.callback=callback;
    static char delegateKey;
    objc_setAssociatedObject(picker,&delegateKey,delegate,OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    picker.delegate=delegate; picker.presentationController.delegate=delegate;
    [vc presentViewController:picker animated:YES completion:nil];
}
void *pr3_folder_access(const char *token,const char **path) {
    @autoreleasepool {
        NSData *bookmark=[[NSData alloc] initWithBase64EncodedString:[NSString stringWithUTF8String:token] options:0];
        if (!bookmark) return NULL;
        BOOL stale=NO;
        NSURL *url=[NSURL URLByResolvingBookmarkData:bookmark options:NSURLBookmarkResolutionWithoutUI relativeToURL:nil bookmarkDataIsStale:&stale error:nil];
        if (!url || !url.fileURL || ![url startAccessingSecurityScopedResource]) return NULL;
        *path=strdup(url.fileSystemRepresentation); // transferred to Rust with the URL
        if (!*path) { [url stopAccessingSecurityScopedResource]; return NULL; }
        return (__bridge_retained void *)url;
    }
}
void pr3_folder_close(void *handle) {
    NSURL *url=(__bridge_transfer NSURL *)handle;
    [url stopAccessingSecurityScopedResource];
}
