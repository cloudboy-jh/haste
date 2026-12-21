#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <ApplicationServices/ApplicationServices.h>
#import <QuartzCore/QuartzCore.h>
#import <dlfcn.h>

// CoreGraphics and AVFoundation can retain the process's launch-time answer.
// Read only this process's current grant, falling back to the public checks
// when the optional preflight isn't available or returns an unknown value.
static int currentGrant(CFStringRef service) {
    static int (*preflight)(CFStringRef, CFDictionaryRef);
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        void *tcc = dlopen("/System/Library/PrivateFrameworks/TCC.framework/Versions/A/TCC", RTLD_LAZY);
        if (tcc) preflight = dlsym(tcc, "TCCAccessPreflight");
    });
    return preflight ? preflight(service, NULL) : -1;
}

bool haste_screen_recording_trusted(void) {
    switch (currentGrant(CFSTR("kTCCServiceScreenCapture"))) {
        case 0: return true;
        case 1:
        case 2: return false;
        default: return CGPreflightScreenCaptureAccess();
    }
}

int32_t haste_microphone_status(void) {
    @autoreleasepool {
        AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        if (status == AVAuthorizationStatusRestricted) return status;
        switch (currentGrant(CFSTR("kTCCServiceMicrophone"))) {
            case 0: return AVAuthorizationStatusAuthorized;
            case 1: return AVAuthorizationStatusDenied;
            case 2: return AVAuthorizationStatusNotDetermined;
            default: return status;
        }
    }
}

void haste_macos_version(int32_t *major, int32_t *minor) {
    NSOperatingSystemVersion os = NSProcessInfo.processInfo.operatingSystemVersion;
    *major = (int32_t)os.majorVersion;
    *minor = (int32_t)os.minorVersion;
}

// Keep in sync with Action in guide.rs.
typedef NS_ENUM(int32_t, HasteGuideAction) {
    HasteDrag = 0, HasteAdd = 1, HasteSwitch = 2, HasteRestricted = 3, HasteAskMicrophone = 4,
};
typedef bool (*HasteGranted)(void);

@interface HasteBundleTile : NSView <NSDraggingSource>
@property(nonatomic, strong) NSURL *bundle;
@property(nonatomic, strong) NSImage *icon;
@property(nonatomic, copy) NSString *name;
@property(nonatomic, strong) NSEvent *press;
@end

@implementation HasteBundleTile
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (void)resetCursorRects {
    [self addCursorRect:self.bounds cursor:NSCursor.openHandCursor];
}
- (void)drawRect:(NSRect)dirtyRect {
    NSRect bounds = NSInsetRect(self.bounds, 0.5, 0.5);
    NSBezierPath *tile = [NSBezierPath bezierPathWithRoundedRect:bounds xRadius:9 yRadius:9];
    [NSColor.controlBackgroundColor setFill];
    [tile fill];
    [NSColor.separatorColor setStroke];
    [tile stroke];
    [self.icon drawInRect:NSMakeRect(8, 6, 36, 36)];
    NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
    style.lineBreakMode = NSLineBreakByTruncatingTail;
    [self.name drawInRect:NSMakeRect(52, 14, bounds.size.width - 84, 19) withAttributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:14 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName: NSColor.labelColor,
        NSParagraphStyleAttributeName: style,
    }];
    [NSColor.tertiaryLabelColor setFill];
    for (int i = 0; i < 6; i++) {
        NSRect dot = NSMakeRect(bounds.size.width - 23 + (i % 2) * 6, 16 + (i / 2) * 6, 3, 3);
        [[NSBezierPath bezierPathWithOvalInRect:dot] fill];
    }
}
- (void)mouseDown:(NSEvent *)event { self.press = event; }
- (void)mouseUp:(NSEvent *)event { self.press = nil; }
- (void)mouseDragged:(NSEvent *)event {
    NSEvent *press = self.press;
    if (!press || hypot(event.locationInWindow.x - press.locationInWindow.x,
                        event.locationInWindow.y - press.locationInWindow.y) < 3) return;
    self.press = nil;
    NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:self.bundle];
    NSBitmapImageRep *bitmap = [self bitmapImageRepForCachingDisplayInRect:self.bounds];
    [self cacheDisplayInRect:self.bounds toBitmapImageRep:bitmap];
    NSImage *image = [[NSImage alloc] initWithSize:self.bounds.size];
    [image addRepresentation:bitmap];
    [item setDraggingFrame:self.bounds contents:image];
    [self beginDraggingSessionWithItems:@[item] event:press source:self];
}
- (NSDragOperation)draggingSession:(NSDraggingSession *)session
        sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
    return NSDragOperationCopy;
}
@end

// Geometry only: the Settings process ID works in every locale and reading
// layer-zero bounds doesn't require Screen Recording or Accessibility.
static NSRect settingsFrame(pid_t pid) {
    NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    CGRect best = CGRectZero;
    for (NSDictionary *window in windows) {
        if ([window[(__bridge NSString *)kCGWindowOwnerPID] intValue] != pid ||
            [window[(__bridge NSString *)kCGWindowLayer] intValue] != 0) continue;
        CGRect frame;
        if (CGRectMakeWithDictionaryRepresentation(
                (__bridge CFDictionaryRef)window[(__bridge NSString *)kCGWindowBounds], &frame) &&
            frame.size.width >= 300 && frame.size.height >= 200 &&
            frame.size.width * frame.size.height > best.size.width * best.size.height) {
            best = frame;
        }
    }
    best.origin.y = NSMaxY(NSScreen.screens.firstObject.frame) - CGRectGetMaxY(best);
    return best;
}

static NSPoint panelOrigin(NSRect settings, NSSize panel) {
    CGFloat area = 0;
    NSRect visible = NSScreen.mainScreen.visibleFrame;
    for (NSScreen *screen in NSScreen.screens) {
        NSRect intersection = NSIntersectionRect(screen.frame, settings);
        CGFloat overlap = NSWidth(intersection) * NSHeight(intersection);
        if (overlap > area) {
            visible = screen.visibleFrame;
            area = overlap;
        }
    }
    visible = NSInsetRect(visible, 8, 8);
    CGFloat x = NSMaxX(settings) + 12;
    CGFloat y = NSMaxY(settings) - panel.height - 64;
    if (x + panel.width > NSMaxX(visible)) {
        x = NSMinX(settings) - panel.width - 12;
        if (x < NSMinX(visible)) {
            // On smaller screens prefer the sidebar over covering the list
            // or its +, including when Settings is full screen.
            x = NSMinX(settings) + 12;
            if (NSMinY(settings) - panel.height - 12 >= NSMinY(visible)) {
                y = NSMinY(settings) - panel.height - 12;
            } else if (NSMaxY(settings) + panel.height + 12 <= NSMaxY(visible)) {
                y = NSMaxY(settings) + 12;
            }
        }
    }
    return NSMakePoint(MAX(NSMinX(visible), MIN(x, NSMaxX(visible) - panel.width)),
                       MAX(NSMinY(visible), MIN(y, NSMaxY(visible) - panel.height)));
}

@interface HastePermissionGuide : NSPanel
@property(nonatomic) HasteGranted granted;
@property(nonatomic, strong) NSTimer *timer;
@property(nonatomic, strong) NSURL *coldLaunchPane;
@property(nonatomic) NSTimeInterval opened;
@property(nonatomic) NSTimeInterval lastVisible;
@property(nonatomic) NSTimeInterval firstVisible;
@end

static HastePermissionGuide *activeGuide;
static NSString *const settingsID = @"com.apple.systempreferences";

@implementation HastePermissionGuide
- (void)dismiss:(id)sender {
    [self.timer invalidate];
    [self orderOut:nil];
    activeGuide = nil;
}
- (void)follow:(NSTimer *)timer {
    if (self.granted()) {
        [self dismiss:nil];
        return;
    }
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    NSRunningApplication *front = workspace.frontmostApplication;
    NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
    NSRect settings = [front.bundleIdentifier isEqualToString:settingsID]
        ? settingsFrame(front.processIdentifier) : NSZeroRect;
    if (NSIsEmptyRect(settings)) {
        if (self.isVisible) [self orderOut:nil];
        // Give a cold launch time to create its window, and allow switching
        // apps or Spaces without ever bringing System Settings back to front.
        if (self.firstVisible) self.coldLaunchPane = nil;
        if (self.lastVisible ? now - self.lastVisible > 60 : now - self.opened > 15) {
            [self dismiss:nil];
        }
        return;
    }
    if (!self.firstVisible) self.firstVisible = now;
    self.lastVisible = now;
    // Session restoration on a cold start can swallow the first deep link.
    if (self.coldLaunchPane && now - self.firstVisible > 0.5) {
        [workspace openURL:self.coldLaunchPane];
        self.coldLaunchPane = nil;
    }
    NSPoint origin = panelOrigin(settings, self.frame.size);
    if (!NSEqualPoints(origin, self.frame.origin)) [self setFrameOrigin:origin];
    if (!self.isVisible) [self orderFrontRegardless];
}
@end

static HastePermissionGuide *makeGuide(NSString *title, NSURL *bundle, HasteGuideAction action) {
    NSString *name = bundle.lastPathComponent.stringByDeletingPathExtension;
    NSString *instruction;
    switch (action) {
        case HasteDrag:
            instruction = [NSString stringWithFormat:@"Drag %@ into the list. If it’s already there, switch it on.", name];
            break;
        case HasteAdd:
            instruction = [NSString stringWithFormat:@"Click the Privacy & Security notification or use + to add %@, then switch it on.", name];
            break;
        case HasteSwitch:
            instruction = [NSString stringWithFormat:@"Switch on %@ in the Microphone list.", name];
            break;
        case HasteRestricted:
            instruction = @"Microphone access is restricted. Check Screen Time or ask your administrator.";
            break;
        case HasteAskMicrophone:
            instruction = @"Run Haste.app or Haste Dev.app to request microphone access.";
            break;
    }
    CGFloat width = 320;
    NSTextField *heading = [NSTextField wrappingLabelWithString:title];
    heading.font = [NSFont systemFontOfSize:14 weight:NSFontWeightSemibold];
    NSTextField *body = [NSTextField wrappingLabelWithString:instruction];
    body.font = [NSFont systemFontOfSize:13];
    body.textColor = NSColor.labelColor;
    CGFloat y = 16 + (action == HasteDrag ? 60 : 0);
    for (NSTextField *label in @[body, heading]) {
        CGFloat w = width - (label == heading ? 56 : 32);
        CGFloat h = ceil([label.cell cellSizeForBounds:NSMakeRect(0, 0, w, CGFLOAT_MAX)].height);
        label.frame = NSMakeRect(16, y, w, h);
        y += h + 5;
    }
    NSRect frame = NSMakeRect(0, 0, width, y + 11);
    HastePermissionGuide *panel = [[HastePermissionGuide alloc]
        initWithContentRect:frame styleMask:NSWindowStyleMaskNonactivatingPanel | NSWindowStyleMaskBorderless
        backing:NSBackingStoreBuffered defer:NO];
    panel.floatingPanel = YES;
    panel.hidesOnDeactivate = NO;
    panel.releasedWhenClosed = NO;
    panel.level = NSFloatingWindowLevel;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                               NSWindowCollectionBehaviorFullScreenAuxiliary;
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = YES;
    NSVisualEffectView *content = [[NSVisualEffectView alloc] initWithFrame:frame];
    content.material = NSVisualEffectMaterialPopover;
    content.state = NSVisualEffectStateActive;
    content.wantsLayer = YES;
    content.layer.cornerRadius = 15;
    content.layer.masksToBounds = YES;
    panel.contentView = content;
    [content addSubview:heading];
    [content addSubview:body];
    NSButton *close = [NSButton buttonWithImage:[NSImage imageNamed:NSImageNameStopProgressTemplate]
                                         target:panel action:@selector(dismiss:)];
    close.bordered = NO;
    close.frame = NSMakeRect(width - 36, NSHeight(frame) - 35, 22, 22);
    close.accessibilityLabel = @"Dismiss guide";
    [content addSubview:close];
    if (action == HasteDrag) {
        HasteBundleTile *tile = [[HasteBundleTile alloc] initWithFrame:NSMakeRect(16, 16, width - 32, 48)];
        tile.bundle = bundle;
        tile.name = name;
        tile.icon = [NSWorkspace.sharedWorkspace iconForFile:bundle.path];
        tile.accessibilityElement = YES;
        tile.accessibilityRole = NSAccessibilityImageRole;
        tile.accessibilityLabel = name;
        [content addSubview:tile];
    }
    return panel;
}

void haste_guide_request(const char *anchor, const char *title, const char *path,
                         HasteGuideAction action, HasteGranted granted) {
    if (!NSThread.isMainThread || !NSApp) return;
    [activeGuide dismiss:nil];
    NSURL *bundle = path ? [NSURL fileURLWithFileSystemRepresentation:path isDirectory:YES relativeToURL:nil] : nil;
    if (action == HasteAskMicrophone) {
        // Only request from an app with a usage description. A bare binary
        // without one can be terminated by macOS. Respect Don't Allow: the
        // next explicit click offers the switch, never a second prompt.
        NSBundle *owner = bundle ? [NSBundle bundleWithURL:bundle] : NSBundle.mainBundle;
        if ([owner objectForInfoDictionaryKey:@"NSMicrophoneUsageDescription"]) {
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL allowed) {
                // The shared permission watcher updates both Settings and the pill.
                (void)allowed;
            }];
            return;
        }
    }
    if (action == HasteAdd) {
        NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
        if (AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options)) return;
    }
    NSURL *pane = [NSURL URLWithString:[NSString stringWithFormat:
        @"x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?%s", anchor]];
    BOOL cold = ![NSRunningApplication runningApplicationsWithBundleIdentifier:settingsID].count;
    if (![NSWorkspace.sharedWorkspace openURL:pane] || !bundle) return;
    activeGuide = makeGuide([NSString stringWithUTF8String:title], bundle, action);
    activeGuide.granted = granted;
    activeGuide.opened = NSProcessInfo.processInfo.systemUptime;
    if (cold) activeGuide.coldLaunchPane = pane;
    activeGuide.timer = [NSTimer timerWithTimeInterval:0.16 target:activeGuide
                                              selector:@selector(follow:) userInfo:nil repeats:YES];
    [NSRunLoop.mainRunLoop addTimer:activeGuide.timer forMode:NSRunLoopCommonModes];
    [activeGuide follow:nil];
}
