// The Settings window (and the welcome view, one of its sections), plus the
// few system calls around it: the config alert, the About panel, the system
// shortcuts, keyboard-layout key names and opening URLs. Bindings live in
// src/settings.rs.
//
// What the window shows is data: Rust sends one JSON object listing the
// sections and their rows, this file draws them with standard controls and
// reports what the user does as (row id, value) pairs. It keeps no settings
// of its own, so after every change Rust sends the whole object again and the
// rows are updated in place (focus and scrolling stay where they are).
//
// { "sections": [ { "id", "title", "symbol", "toolbar": bool, "rows": [ … ] } ],
//   "banner": { "text", "button", "id" } | null }
// A row: "id", "kind", "label" (left column), "title", "value", "enabled",
// "hidden", "detail" (small text below), "warning" (the same with a warning
// sign) and per kind:
//   check     value "true"/"false"
//   popup     options: [ { "value", "title" } ]
//   slider    min, max
//   folder    value: the path shown; clear: bool (offers a Clear button)
//   shortcut  value: the keys as shown, "" when unset
//   status    state: "ok" | "bad" | "off"; button, button_id
//   buttons   buttons: [ { "id", "title", "enabled", "default" } ]
//   note      title: wrapped text over the control column
//   header    title and detail beside the app icon, over both columns
//   line      a separator

#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#include <stdint.h>
#include "shim.h"

typedef void (*bugle_settings_callback_t)(const char *id, const char *value);

static const CGFloat kWidth = 600, kMargin = 28, kLabelWidth = 150, kColumnGap = 10;
static CGFloat controlWidth(void) { return kWidth - 2 * kMargin - kLabelWidth - kColumnGap; }

@class BugleSettings;
static BugleSettings *g_settings;
static bugle_settings_callback_t g_settings_cb;

static void report(NSString *ident, NSString *value) {
    if (g_settings_cb && ident) g_settings_cb(ident.UTF8String, (value ?: @"").UTF8String);
}

static NSString *text_of(NSDictionary *d, NSString *key) {
    id v = d[key];
    return [v isKindOfClass:NSString.class] ? v : @"";
}

static BOOL flag_of(NSDictionary *d, NSString *key, BOOL otherwise) {
    id v = d[key];
    return [v isKindOfClass:NSNumber.class] ? [v boolValue] : otherwise;
}

static NSArray *list_of(NSDictionary *d, NSString *key) {
    id v = d[key];
    return [v isKindOfClass:NSArray.class] ? v : @[];
}

/// Never squeezed by the stacks around it, which hug their content.
static void keep_height(NSView *v) {
    [v setContentCompressionResistancePriority:NSLayoutPriorityRequired forOrientation:NSLayoutConstraintOrientationVertical];
}

static NSTextField *wrapping(NSString *text, CGFloat width, BOOL small) {
    NSTextField *l = [NSTextField wrappingLabelWithString:text];
    l.font = [NSFont systemFontOfSize:small ? NSFont.smallSystemFontSize : NSFont.systemFontSize];
    l.textColor = small ? NSColor.secondaryLabelColor : NSColor.labelColor;
    l.selectable = NO;
    l.preferredMaxLayoutWidth = width;
    l.translatesAutoresizingMaskIntoConstraints = NO;
    [l.widthAnchor constraintLessThanOrEqualToConstant:width].active = YES;
    keep_height(l);
    return l;
}

static NSImageView *symbol(NSString *name, NSString *description, NSColor *tint) {
    NSImageView *v = [NSImageView imageViewWithImage:[NSImage imageWithSystemSymbolName:name accessibilityDescription:description] ?: [NSImage new]];
    v.contentTintColor = tint;
    [v setContentHuggingPriority:NSLayoutPriorityRequired forOrientation:NSLayoutConstraintOrientationHorizontal];
    [v setContentCompressionResistancePriority:NSLayoutPriorityRequired forOrientation:NSLayoutConstraintOrientationHorizontal];
    return v;
}

static NSStackView *stack(NSUserInterfaceLayoutOrientation orientation, CGFloat spacing, NSArray<NSView *> *views) {
    NSStackView *s = [NSStackView stackViewWithViews:views];
    s.orientation = orientation;
    s.alignment = orientation == NSUserInterfaceLayoutOrientationVertical ? NSLayoutAttributeLeading : NSLayoutAttributeCenterY;
    s.spacing = spacing;
    s.detachesHiddenViews = YES;
    [s setHuggingPriority:NSLayoutPriorityDefaultHigh forOrientation:NSLayoutConstraintOrientationVertical];
    return s;
}

// ---------------------------------------------------------------------------
// Shortcut recorder
// ---------------------------------------------------------------------------

/// A push button showing a key combination. Pressing it (a click, or Space
/// while it has the focus) waits for the next key press and reports
/// "<key code>:<modifiers>" (1 command, 2 shift, 4 option, 8 control). Esc
/// cancels, Delete without modifiers clears.
@interface BugleShortcutButton : NSButton
@property(nonatomic, copy) NSString *rowId;
@property(nonatomic, copy) NSString *shown;
@property(nonatomic) BOOL recording;
- (void)stopRecording;
- (BOOL)take:(NSEvent *)event;
@end

static BugleShortcutButton *g_recorder;

@implementation BugleShortcutButton
- (BOOL)acceptsFirstResponder { return YES; }

- (void)display:(NSString *)text dim:(BOOL)dim {
    NSMutableParagraphStyle *p = [[NSMutableParagraphStyle alloc] init];
    p.alignment = NSTextAlignmentCenter;
    self.attributedTitle = [[NSAttributedString alloc]
        initWithString:text
            attributes:@{
                NSFontAttributeName : [NSFont systemFontOfSize:NSFont.systemFontSize],
                NSForegroundColorAttributeName : dim ? NSColor.secondaryLabelColor : NSColor.controlTextColor,
                NSParagraphStyleAttributeName : p,
            }];
}

- (void)refresh {
    if (self.recording) [self display:@"Type shortcut…" dim:YES];
    else if (self.shown.length) [self display:self.shown dim:NO];
    else [self display:@"None" dim:YES];
    [self setAccessibilityValue:self.recording ? @"Type the new shortcut" : (self.shown.length ? self.shown : @"None")];
}

- (void)startRecording {
    if (g_recorder && g_recorder != self) [g_recorder stopRecording];
    g_recorder = self;
    self.recording = YES;
    [self.window makeFirstResponder:self];
    [self refresh];
    // Bugle's own hotkeys would swallow the press: Rust lets go of them.
    report(@"shortcut:begin", self.rowId);
}

- (void)stopRecording {
    if (!self.recording) return;
    self.recording = NO;
    if (g_recorder == self) g_recorder = nil;
    [self refresh];
    report(@"shortcut:end", self.rowId);
}

- (BOOL)resignFirstResponder {
    [self stopRecording];
    return [super resignFirstResponder];
}

- (BOOL)take:(NSEvent *)event {
    if (!self.recording) return NO;
    NSEventModifierFlags f = event.modifierFlags;
    int mods = (f & NSEventModifierFlagCommand ? 1 : 0) | (f & NSEventModifierFlagShift ? 2 : 0) |
               (f & NSEventModifierFlagOption ? 4 : 0) | (f & NSEventModifierFlagControl ? 8 : 0);
    if (event.type == NSEventTypeFlagsChanged) {
        NSMutableString *held = [NSMutableString string];
        if (mods & 8) [held appendString:@"⌃"];
        if (mods & 4) [held appendString:@"⌥"];
        if (mods & 2) [held appendString:@"⇧"];
        if (mods & 1) [held appendString:@"⌘"];
        [self display:held.length ? [held stringByAppendingString:@"…"] : @"Type shortcut…" dim:YES];
        return YES;
    }
    if (event.type != NSEventTypeKeyDown) return NO;
    if (event.isARepeat) return YES;
    NSString *ident = self.rowId;
    unsigned short code = event.keyCode;
    [self stopRecording];
    if (mods == 0 && code == kVK_Escape) return YES;
    if (mods == 0 && (code == kVK_Delete || code == kVK_ForwardDelete)) report(ident, @"");
    else report(ident, [NSString stringWithFormat:@"%d:%d", (int)code, mods]);
    return YES;
}
@end

// ---------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------

// The app has no main menu (no Edit or File menu), so the usual keys are
// mapped here, as the editors do.
@interface BugleSettingsWindow : NSWindow
@end

@implementation BugleSettingsWindow
- (BOOL)performKeyEquivalent:(NSEvent *)event {
    if ([g_recorder take:event]) return YES;
    NSEventModifierFlags mods = event.modifierFlags & NSEventModifierFlagDeviceIndependentFlagsMask;
    if ((mods & NSEventModifierFlagCommand) && !(mods & (NSEventModifierFlagControl | NSEventModifierFlagOption))) {
        BOOL shift = (mods & NSEventModifierFlagShift) != 0;
        NSString *key = event.charactersIgnoringModifiers.lowercaseString;
        SEL action = NULL;
        if ([key isEqualToString:@"c"]) action = @selector(copy:);
        else if ([key isEqualToString:@"v"]) action = @selector(paste:);
        else if ([key isEqualToString:@"x"]) action = @selector(cut:);
        else if ([key isEqualToString:@"a"]) action = @selector(selectAll:);
        else if ([key isEqualToString:@"z"]) action = shift ? NSSelectorFromString(@"redo:") : NSSelectorFromString(@"undo:");
        else if ([key isEqualToString:@"m"]) {
            [self performMiniaturize:nil];
            return YES;
        } else if ([key isEqualToString:@"w"]) {
            [self performClose:nil];
            return YES;
        }
        if (action && [NSApp sendAction:action to:nil from:self]) return YES;
    }
    return [super performKeyEquivalent:event];
}

- (void)sendEvent:(NSEvent *)event {
    if (g_recorder) {
        if ([g_recorder take:event]) return;
        if (event.type == NSEventTypeLeftMouseDown) {
            NSView *hit = [self.contentView.superview hitTest:event.locationInWindow];
            if (![hit isDescendantOf:g_recorder]) [g_recorder stopRecording];
        }
    }
    [super sendEvent:event];
}
@end

/// One row of a section and the views an update may touch.
@interface BugleRow : NSObject
@property(nonatomic, copy) NSString *rowId, *kind;
@property(nonatomic, strong) NSGridRow *gridRow;
@property(nonatomic, strong) NSTextField *label, *text, *detail, *warning;
@property(nonatomic, strong) NSView *view, *warningBox;
@property(nonatomic, strong) NSControl *control;
@property(nonatomic, strong) NSImageView *icon;
@property(nonatomic, strong) NSButton *extra;
@property(nonatomic, strong) NSArray<NSButton *> *buttons;
@end
@implementation BugleRow
@end

@interface BugleSection : NSObject
@property(nonatomic, copy) NSString *ident, *title, *symbolName, *signature;
@property(nonatomic) BOOL inToolbar;
@property(nonatomic, strong) NSView *view;
@property(nonatomic, strong) NSArray<BugleRow *> *rows;
@property(nonatomic, strong) NSView *banner;
@property(nonatomic, strong) NSTextField *bannerText;
@property(nonatomic, strong) NSButton *bannerButton;
@end
@implementation BugleSection
@end

@interface BugleSettings : NSObject <NSWindowDelegate, NSToolbarDelegate>
@property(nonatomic, strong) BugleSettingsWindow *window;
@property(nonatomic, strong) NSArray<BugleSection *> *sections;
@property(nonatomic, strong) BugleSection *current;
- (void)update:(NSDictionary *)model;
- (void)select:(NSString *)ident animate:(BOOL)animate;
@end

@implementation BugleSettings

// --- actions ---------------------------------------------------------------

- (void)toggled:(NSButton *)b { report(b.identifier, b.state == NSControlStateValueOn ? @"true" : @"false"); }
- (void)picked:(NSPopUpButton *)p { report(p.identifier, p.selectedItem.representedObject); }
- (void)pressed:(NSButton *)b { report(b.identifier, @""); }
- (void)record:(BugleShortcutButton *)b { b.recording ? [b stopRecording] : [b startRecording]; }

- (void)slid:(NSSlider *)s {
    for (BugleRow *r in self.current.rows) {
        if (r.control == s) r.text.stringValue = [NSString stringWithFormat:@"%ld", (long)s.integerValue];
    }
    // Every report is written to the file: once per drag, not per pixel.
    NSEventType t = NSApp.currentEvent.type;
    if (t == NSEventTypeLeftMouseDragged || t == NSEventTypeLeftMouseDown) return;
    report(s.identifier, [NSString stringWithFormat:@"%ld", (long)s.integerValue]);
}

- (void)choose:(NSButton *)b {
    NSOpenPanel *p = [NSOpenPanel openPanel];
    p.canChooseDirectories = YES;
    p.canChooseFiles = NO;
    p.canCreateDirectories = YES;
    p.prompt = @"Choose";
    NSString *ident = b.identifier;
    NSString *now = b.toolTip;
    if (now.length) p.directoryURL = [NSURL fileURLWithPath:now.stringByExpandingTildeInPath isDirectory:YES];
    [p beginSheetModalForWindow:self.window
              completionHandler:^(NSModalResponse r) {
                  if (r == NSModalResponseOK && p.URL.path) report(ident, p.URL.path);
              }];
}

// --- building --------------------------------------------------------------

- (NSButton *)button:(NSString *)title ident:(NSString *)ident action:(SEL)action {
    NSButton *b = [NSButton buttonWithTitle:title target:self action:action];
    b.identifier = ident;
    [b setContentCompressionResistancePriority:NSLayoutPriorityRequired forOrientation:NSLayoutConstraintOrientationHorizontal];
    keep_height(b);
    return b;
}

- (BugleRow *)buildRow:(NSDictionary *)d {
    BugleRow *r = [[BugleRow alloc] init];
    r.rowId = text_of(d, @"id");
    r.kind = text_of(d, @"kind");
    NSString *k = r.kind;
    CGFloat width = controlWidth();
    NSView *main = nil;
    if ([k isEqualToString:@"line"]) {
        NSBox *line = [[NSBox alloc] init];
        line.boxType = NSBoxSeparator;
        r.view = line;
        return r;
    }
    if ([k isEqualToString:@"header"]) {
        NSImageView *icon = [NSImageView imageViewWithImage:NSApp.applicationIconImage ?: [NSImage new]];
        icon.translatesAutoresizingMaskIntoConstraints = NO;
        [icon.widthAnchor constraintEqualToConstant:64].active = YES;
        [icon.heightAnchor constraintEqualToConstant:64].active = YES;
        [icon setAccessibilityElement:NO];
        CGFloat w = kWidth - 2 * kMargin - 64 - 16;
        r.text = wrapping(@"", w, NO);
        r.text.font = [NSFont systemFontOfSize:20 weight:NSFontWeightSemibold];
        r.detail = wrapping(@"", w, NO);
        r.view = stack(NSUserInterfaceLayoutOrientationHorizontal, 16,
                       @[ icon, stack(NSUserInterfaceLayoutOrientationVertical, 4, @[ r.text, r.detail ]) ]);
        return r;
    }
    if ([k isEqualToString:@"check"]) {
        NSButton *b = [NSButton checkboxWithTitle:@"" target:self action:@selector(toggled:)];
        main = r.control = b;
    } else if ([k isEqualToString:@"popup"]) {
        NSPopUpButton *p = [[NSPopUpButton alloc] initWithFrame:NSZeroRect pullsDown:NO];
        p.target = self;
        p.action = @selector(picked:);
        main = r.control = p;
    } else if ([k isEqualToString:@"slider"]) {
        NSSlider *s = [NSSlider sliderWithValue:0 minValue:0 maxValue:1 target:self action:@selector(slid:)];
        s.translatesAutoresizingMaskIntoConstraints = NO;
        [s.widthAnchor constraintEqualToConstant:200].active = YES;
        r.control = s;
        r.text = [NSTextField labelWithString:@""];
        r.text.font = [NSFont monospacedDigitSystemFontOfSize:NSFont.systemFontSize weight:NSFontWeightRegular];
        main = stack(NSUserInterfaceLayoutOrientationHorizontal, 8, @[ s, r.text ]);
    } else if ([k isEqualToString:@"folder"]) {
        NSImageView *icon = symbol(@"folder", nil, NSColor.secondaryLabelColor);
        [icon setAccessibilityElement:NO];
        r.text = [NSTextField labelWithString:@""];
        r.text.lineBreakMode = NSLineBreakByTruncatingMiddle;
        r.text.translatesAutoresizingMaskIntoConstraints = NO;
        [r.text setContentCompressionResistancePriority:NSLayoutPriorityDefaultLow forOrientation:NSLayoutConstraintOrientationHorizontal];
        NSButton *b = [self button:@"Choose…" ident:r.rowId action:@selector(choose:)];
        r.control = b;
        r.extra = [self button:@"Clear" ident:r.rowId action:@selector(pressed:)];
        NSStackView *s = stack(NSUserInterfaceLayoutOrientationHorizontal, 6, @[ icon, r.text, b, r.extra ]);
        [s setCustomSpacing:12 afterView:r.text];
        s.translatesAutoresizingMaskIntoConstraints = NO;
        [s.widthAnchor constraintLessThanOrEqualToConstant:width].active = YES;
        main = s;
    } else if ([k isEqualToString:@"shortcut"]) {
        BugleShortcutButton *b = [[BugleShortcutButton alloc] init];
        b.bezelStyle = NSBezelStyleRounded;
        [b setButtonType:NSButtonTypeMomentaryPushIn];
        b.target = self;
        b.action = @selector(record:);
        b.rowId = r.rowId;
        b.translatesAutoresizingMaskIntoConstraints = NO;
        [b.widthAnchor constraintEqualToConstant:140].active = YES;
        r.control = b;
        NSImage *x = [NSImage imageWithSystemSymbolName:@"xmark.circle.fill" accessibilityDescription:@"Clear"];
        r.extra = [NSButton buttonWithImage:x ?: [NSImage new] target:self action:@selector(pressed:)];
        r.extra.bordered = NO;
        r.extra.identifier = r.rowId;
        r.extra.contentTintColor = NSColor.tertiaryLabelColor;
        r.extra.toolTip = @"Remove this shortcut";
        main = stack(NSUserInterfaceLayoutOrientationHorizontal, 6, @[ b, r.extra ]);
    } else if ([k isEqualToString:@"status"]) {
        r.icon = symbol(@"circle.fill", nil, NSColor.secondaryLabelColor);
        r.text = [NSTextField labelWithString:@""];
        r.extra = [self button:@"" ident:@"" action:@selector(pressed:)];
        NSStackView *s = stack(NSUserInterfaceLayoutOrientationHorizontal, 6, @[ r.icon, r.text, r.extra ]);
        [s setCustomSpacing:12 afterView:r.text];
        main = s;
    } else if ([k isEqualToString:@"buttons"]) {
        NSMutableArray<NSButton *> *buttons = [NSMutableArray array];
        for (NSDictionary *b in list_of(d, @"buttons")) {
            [buttons addObject:[self button:text_of(b, @"title") ident:text_of(b, @"id") action:@selector(pressed:)]];
        }
        r.buttons = buttons;
        main = stack(NSUserInterfaceLayoutOrientationHorizontal, 8, buttons);
    } else {  // note
        main = r.text = wrapping(@"", width, YES);
    }
    if (r.control && !r.control.identifier.length) r.control.identifier = r.rowId;
    if (r.control) keep_height(r.control);
    r.label = [NSTextField labelWithString:text_of(d, @"label")];
    r.label.alignment = NSTextAlignmentRight;
    r.detail = wrapping(@"", width, YES);
    r.warning = wrapping(@"", width - 22, YES);
    NSImageView *sign = symbol(@"exclamationmark.triangle.fill", @"Warning", NSColor.systemOrangeColor);
    NSStackView *box = stack(NSUserInterfaceLayoutOrientationHorizontal, 6, @[ sign, r.warning ]);
    box.alignment = NSLayoutAttributeTop;
    r.warningBox = box;
    NSStackView *column = stack(NSUserInterfaceLayoutOrientationVertical, 4, @[ main, r.detail, r.warningBox ]);
    r.view = column;
    return r;
}

/// Sets an update's text and visibility on `r`. A row's structure (its kind,
/// its number of buttons) never changes without a rebuild.
- (void)fill:(BugleRow *)r with:(NSDictionary *)d {
    NSString *k = r.kind;
    r.gridRow.hidden = flag_of(d, @"hidden", NO);
    if ([k isEqualToString:@"line"]) return;
    BOOL enabled = flag_of(d, @"enabled", YES);
    NSString *title = text_of(d, @"title"), *value = text_of(d, @"value"), *label = text_of(d, @"label");
    r.label.stringValue = label;
    r.control.enabled = enabled;
    NSString *detail = text_of(d, @"detail"), *warning = text_of(d, @"warning");
    r.detail.stringValue = detail;
    r.detail.hidden = detail.length == 0;
    r.warning.stringValue = warning;
    r.warningBox.hidden = warning.length == 0;
    // "Save to:" reads better without its colon.
    NSString *spoken = [label stringByTrimmingCharactersInSet:[NSCharacterSet characterSetWithCharactersInString:@": "]];
    NSString *help = warning.length ? warning : detail;
    [r.control setAccessibilityHelp:help.length ? help : nil];

    if ([k isEqualToString:@"header"] || [k isEqualToString:@"note"]) {
        r.text.stringValue = title;
    } else if ([k isEqualToString:@"check"]) {
        NSButton *b = (NSButton *)r.control;
        b.title = title;
        b.state = [value isEqualToString:@"true"] ? NSControlStateValueOn : NSControlStateValueOff;
    } else if ([k isEqualToString:@"popup"]) {
        NSPopUpButton *p = (NSPopUpButton *)r.control;
        NSArray *options = list_of(d, @"options");
        NSArray *now = [p.itemArray valueForKey:@"representedObject"];
        if (![now isEqual:[options valueForKey:@"value"]]) {
            [p removeAllItems];
            for (NSDictionary *o in options) {
                NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:text_of(o, @"title") action:NULL keyEquivalent:@""];
                item.representedObject = text_of(o, @"value");
                [p.menu addItem:item];
            }
        }
        NSInteger i = [p indexOfItemWithRepresentedObject:value];
        if (i >= 0) [p selectItemAtIndex:i];
        [p setAccessibilityLabel:spoken];
    } else if ([k isEqualToString:@"slider"]) {
        NSSlider *s = (NSSlider *)r.control;
        s.minValue = [d[@"min"] doubleValue];
        s.maxValue = [d[@"max"] doubleValue];
        s.doubleValue = value.doubleValue;
        r.text.stringValue = value;
        r.text.textColor = enabled ? NSColor.labelColor : NSColor.disabledControlTextColor;
        [s setAccessibilityLabel:spoken];
    } else if ([k isEqualToString:@"folder"]) {
        r.text.stringValue = value.length ? value.stringByAbbreviatingWithTildeInPath : title;
        r.text.textColor = value.length ? NSColor.labelColor : NSColor.secondaryLabelColor;
        r.text.toolTip = value;
        r.control.toolTip = value;
        r.extra.hidden = !flag_of(d, @"clear", NO) || value.length == 0;
        r.extra.enabled = enabled;
        [r.control setAccessibilityLabel:[NSString stringWithFormat:@"Choose folder, %@", spoken]];
        [r.extra setAccessibilityLabel:[NSString stringWithFormat:@"Clear folder, %@", spoken]];
    } else if ([k isEqualToString:@"shortcut"]) {
        BugleShortcutButton *b = (BugleShortcutButton *)r.control;
        b.shown = value;
        if (!b.recording) [b refresh];
        r.extra.hidden = value.length == 0;
        [b setAccessibilityLabel:[NSString stringWithFormat:@"Shortcut for %@", spoken]];
        [r.extra setAccessibilityLabel:[NSString stringWithFormat:@"Remove shortcut for %@", spoken]];
    } else if ([k isEqualToString:@"status"]) {
        NSString *state = text_of(d, @"state");
        BOOL ok = [state isEqualToString:@"ok"], bad = [state isEqualToString:@"bad"];
        r.icon.image = [NSImage imageWithSystemSymbolName:ok ? @"checkmark.circle.fill" : bad ? @"exclamationmark.circle.fill" : @"minus.circle"
                                 accessibilityDescription:nil];
        r.icon.contentTintColor = ok ? NSColor.systemGreenColor : bad ? NSColor.systemOrangeColor : NSColor.secondaryLabelColor;
        [r.icon setAccessibilityElement:NO];
        r.text.stringValue = title;
        [r.text setAccessibilityLabel:[NSString stringWithFormat:@"%@: %@", spoken, title]];
        r.extra.title = text_of(d, @"button");
        r.extra.identifier = text_of(d, @"button_id");
        r.extra.hidden = r.extra.title.length == 0;
        [r.extra setAccessibilityLabel:[NSString stringWithFormat:@"%@ %@", r.extra.title, spoken]];
    } else if ([k isEqualToString:@"buttons"]) {
        NSArray *specs = list_of(d, @"buttons");
        for (NSUInteger i = 0; i < r.buttons.count && i < specs.count; i++) {
            NSButton *b = r.buttons[i];
            b.title = text_of(specs[i], @"title");
            b.enabled = flag_of(specs[i], @"enabled", YES);
            b.keyEquivalent = flag_of(specs[i], @"default", NO) ? @"\r" : @"";
        }
    }
}

static NSString *signature(NSDictionary *section) {
    NSMutableString *s = [NSMutableString string];
    for (NSDictionary *r in list_of(section, @"rows")) {
        [s appendFormat:@"%@/%@/%lu;", text_of(r, @"kind"), text_of(r, @"id"), (unsigned long)list_of(r, @"buttons").count];
    }
    return s;
}

- (BugleSection *)buildSection:(NSDictionary *)d {
    BugleSection *s = [[BugleSection alloc] init];
    s.ident = text_of(d, @"id");
    s.title = text_of(d, @"title");
    s.symbolName = text_of(d, @"symbol");
    s.inToolbar = flag_of(d, @"toolbar", YES);
    s.signature = signature(d);
    NSGridView *grid = [NSGridView gridViewWithNumberOfColumns:2 rows:0];
    grid.translatesAutoresizingMaskIntoConstraints = NO;
    grid.columnSpacing = kColumnGap;
    grid.rowSpacing = 10;
    grid.rowAlignment = NSGridRowAlignmentNone;
    [grid columnAtIndex:0].width = kLabelWidth;
    [grid columnAtIndex:0].xPlacement = NSGridCellPlacementTrailing;
    [grid columnAtIndex:1].width = controlWidth();
    [grid columnAtIndex:1].xPlacement = NSGridCellPlacementLeading;
    NSMutableArray<BugleRow *> *rows = [NSMutableArray array];
    for (NSDictionary *rd in list_of(d, @"rows")) {
        BugleRow *r = [self buildRow:rd];
        BOOL wide = !r.label;
        r.gridRow = [grid addRowWithViews:wide ? @[ r.view ] : @[ r.label, r.view ]];
        if (wide) {
            [r.gridRow mergeCellsInRange:NSMakeRange(0, 2)];
            NSGridCell *c = [r.gridRow cellAtIndex:0];
            c.xPlacement = [r.kind isEqualToString:@"line"] ? NSGridCellPlacementFill : NSGridCellPlacementLeading;
            r.gridRow.topPadding = [r.kind isEqualToString:@"line"] ? 4 : 0;
            r.gridRow.bottomPadding = [r.kind isEqualToString:@"line"] ? 4 : 8;
        } else {
            // On the baseline of the row's text. The grid's own baseline
            // alignment would take a nested stack's, which is not that.
            NSView *text = r.text ?: r.control ?: r.buttons.firstObject;
            NSGridCell *c = [r.gridRow cellAtIndex:0];
            c.yPlacement = NSGridCellPlacementNone;
            c.customPlacementConstraints = @[ [r.label.firstBaselineAnchor constraintEqualToAnchor:text.firstBaselineAnchor] ];
        }
        [rows addObject:r];
    }
    s.rows = rows;

    s.bannerText = wrapping(@"", kWidth - 2 * kMargin - 190, NO);
    s.bannerButton = [self button:@"" ident:@"" action:@selector(pressed:)];
    NSImageView *info = symbol(@"info.circle", nil, NSColor.secondaryLabelColor);
    [info setAccessibilityElement:NO];
    s.banner = stack(NSUserInterfaceLayoutOrientationHorizontal, 8, @[ info, s.bannerText, s.bannerButton ]);

    NSStackView *all = stack(NSUserInterfaceLayoutOrientationVertical, 18, @[ grid, s.banner ]);
    all.translatesAutoresizingMaskIntoConstraints = NO;
    NSView *v = [[NSView alloc] init];
    v.translatesAutoresizingMaskIntoConstraints = NO;
    [v addSubview:all];
    [NSLayoutConstraint activateConstraints:@[
        [v.widthAnchor constraintEqualToConstant:kWidth],
        [all.topAnchor constraintEqualToAnchor:v.topAnchor constant:22],
        [all.leadingAnchor constraintEqualToAnchor:v.leadingAnchor constant:kMargin],
        [all.trailingAnchor constraintLessThanOrEqualToAnchor:v.trailingAnchor constant:-kMargin],
        [all.bottomAnchor constraintEqualToAnchor:v.bottomAnchor constant:-24],
    ]];
    s.view = v;
    return s;
}

- (void)fillSection:(BugleSection *)s with:(NSDictionary *)d banner:(NSDictionary *)banner {
    NSArray *rows = list_of(d, @"rows");
    for (NSUInteger i = 0; i < s.rows.count && i < rows.count; i++) [self fill:s.rows[i] with:rows[i]];
    NSString *text = [banner isKindOfClass:NSDictionary.class] ? text_of(banner, @"text") : @"";
    s.banner.hidden = text.length == 0;
    s.bannerText.stringValue = text;
    if (text.length) {
        s.bannerButton.title = text_of(banner, @"button");
        s.bannerButton.identifier = text_of(banner, @"id");
        s.bannerButton.hidden = s.bannerButton.title.length == 0;
    }
}

- (void)build {
    BugleSettingsWindow *w = [[BugleSettingsWindow alloc] initWithContentRect:NSMakeRect(0, 0, kWidth, 300)
                                                                    styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                                                                              NSWindowStyleMaskMiniaturizable
                                                                      backing:NSBackingStoreBuffered
                                                                        defer:YES];
    w.releasedWhenClosed = NO;
    w.delegate = self;
    w.toolbarStyle = NSWindowToolbarStylePreference;
    w.collectionBehavior = NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenNone;
    self.window = w;
}

- (void)update:(NSDictionary *)model {
    NSArray *wanted = list_of(model, @"sections");
    NSString *was = self.current.ident;
    BOOL rebuild = self.sections.count != wanted.count;
    for (NSUInteger i = 0; !rebuild && i < wanted.count; i++) {
        rebuild = ![self.sections[i].signature isEqualToString:signature(wanted[i])] || ![self.sections[i].ident isEqualToString:text_of(wanted[i], @"id")];
    }
    if (rebuild) {
        [g_recorder stopRecording];
        NSMutableArray *sections = [NSMutableArray array];
        for (NSDictionary *d in wanted) [sections addObject:[self buildSection:d]];
        self.sections = sections;
        self.current = nil;
        NSToolbar *bar = [[NSToolbar alloc] initWithIdentifier:@"BugleSettings"];
        bar.delegate = self;
        bar.allowsUserCustomization = NO;
        bar.displayMode = NSToolbarDisplayModeIconAndLabel;
        self.window.toolbar = bar;
    }
    for (NSUInteger i = 0; i < wanted.count; i++) {
        [self fillSection:self.sections[i] with:wanted[i] banner:model[@"banner"]];
    }
    if (rebuild && was) [self select:was animate:NO];
    else if (self.current) [self fit:self.window.isVisible];
}

- (BugleSection *)section:(NSString *)ident {
    for (BugleSection *s in self.sections) if ([s.ident isEqualToString:ident]) return s;
    return nil;
}

/// Size the window to its section, keeping the title bar where it is.
- (void)fit:(BOOL)animate {
    NSView *v = self.current.view;
    [v layoutSubtreeIfNeeded];
    NSRect old = self.window.frame;
    NSRect frame = [self.window frameRectForContentRect:NSMakeRect(0, 0, kWidth, ceil(v.fittingSize.height))];
    // frameRectForContentRect leaves the toolbar out.
    CGFloat chrome = NSHeight(old) - NSHeight(self.window.contentLayoutRect);
    frame.size.height = ceil(v.fittingSize.height) + chrome;
    frame.origin = NSMakePoint(NSMinX(old), NSMaxY(old) - NSHeight(frame));
    // Moved up rather than behind the Dock, as long as there is room.
    NSRect screen = (self.window.screen ?: NSScreen.mainScreen).visibleFrame;
    if (NSMinY(frame) < NSMinY(screen)) frame.origin.y = MIN(NSMinY(screen), NSMaxY(screen) - NSHeight(frame));
    if (fabs(NSHeight(frame) - NSHeight(old)) < 0.5 && fabs(NSWidth(frame) - NSWidth(old)) < 0.5) return;
    [self.window setFrame:frame display:YES animate:animate];
}

- (void)select:(NSString *)ident animate:(BOOL)animate {
    BugleSection *s = [self section:ident] ?: self.sections.firstObject;
    if (!s) return;
    if (s != self.current) {
        [g_recorder stopRecording];
        [self.window makeFirstResponder:nil];
        self.current = s;
        NSView *host = [[NSView alloc] init];
        [host addSubview:s.view];
        [NSLayoutConstraint activateConstraints:@[
            [s.view.centerXAnchor constraintEqualToAnchor:host.centerXAnchor],
            [s.view.topAnchor constraintEqualToAnchor:host.safeAreaLayoutGuide.topAnchor],
        ]];
        self.window.contentView = host;
        self.window.title = s.title;
        self.window.toolbar.visible = s.inToolbar;
        if (s.inToolbar) self.window.toolbar.selectedItemIdentifier = s.ident;
        [self.window recalculateKeyViewLoop];
        report(@"section", s.ident);
    }
    [self fit:animate];
}

// --- toolbar ---------------------------------------------------------------

- (NSArray<NSToolbarItemIdentifier> *)idents {
    NSMutableArray *a = [NSMutableArray array];
    for (BugleSection *s in self.sections) if (s.inToolbar) [a addObject:s.ident];
    return a;
}
- (NSArray<NSToolbarItemIdentifier> *)toolbarAllowedItemIdentifiers:(NSToolbar *)t { return [self idents]; }
- (NSArray<NSToolbarItemIdentifier> *)toolbarDefaultItemIdentifiers:(NSToolbar *)t { return [self idents]; }
- (NSArray<NSToolbarItemIdentifier> *)toolbarSelectableItemIdentifiers:(NSToolbar *)t { return [self idents]; }

- (NSToolbarItem *)toolbar:(NSToolbar *)t itemForItemIdentifier:(NSToolbarItemIdentifier)ident willBeInsertedIntoToolbar:(BOOL)flag {
    BugleSection *s = [self section:ident];
    NSToolbarItem *i = [[NSToolbarItem alloc] initWithItemIdentifier:ident];
    i.label = s.title;
    i.image = [NSImage imageWithSystemSymbolName:s.symbolName accessibilityDescription:s.title];
    i.target = self;
    i.action = @selector(tab:);
    return i;
}
- (void)tab:(NSToolbarItem *)i { [self select:i.itemIdentifier animate:YES]; }

// --- window ----------------------------------------------------------------

- (void)windowDidResignKey:(NSNotification *)n { [g_recorder stopRecording]; }

- (void)windowWillClose:(NSNotification *)n {
    [g_recorder stopRecording];
    self.window.delegate = nil;
    BugleSettings *keep = self;
    if (g_settings == self) g_settings = nil;
    report(@"closed", @"");
    dispatch_async(dispatch_get_main_queue(), ^{
        // Focus goes to an open editor, else back to the app the user came from.
        bugle_editor_window_closed();
        (void)keep;
    });
}
@end

static NSDictionary *parse(const char *json) {
    NSData *d = [NSData dataWithBytes:json ?: "" length:json ? strlen(json) : 0];
    id v = [NSJSONSerialization JSONObjectWithData:d options:0 error:nil];
    return [v isKindOfClass:NSDictionary.class] ? v : @{};
}

/// Open the window (or bring it to the front) with `json` on `section`.
/// `cb` gets every user action as (id, value): a row's id with its new
/// value, a button's id with "", "section" with the section now showing,
/// "shortcut:begin" / "shortcut:end" around a recording, and "closed".
/// Main thread only; `cb` runs on it, possibly before this returns.
void bugle_settings_show(const char *json, const char *section, bugle_settings_callback_t cb) {
    if (![NSThread isMainThread]) return;
    @autoreleasepool {
        g_settings_cb = cb;
        BOOL opening = g_settings == nil;
        if (opening) {
            g_settings = [[BugleSettings alloc] init];
            [g_settings build];
        }
        BugleSettings *s = g_settings;
        [s update:parse(json)];
        [s select:[NSString stringWithUTF8String:section ?: ""] animate:!opening];
        if (opening) [s.window center];
        [s.window deminiaturize:nil];
        // A menu-bar app is not frontmost; without this the window opens
        // behind the active app's windows and gets no keys.
        [NSApp activateIgnoringOtherApps:YES];
        [s.window makeKeyAndOrderFront:nil];
    }
}

/// Show `json` in the open window. No-op when it is closed. Main thread only.
void bugle_settings_update(const char *json) {
    @autoreleasepool {
        [g_settings update:parse(json)];
    }
}

int32_t bugle_settings_open(void) { return g_settings ? 1 : 0; }

/// Close the window as its close button does. Main thread only.
void bugle_settings_close(void) { [g_settings.window close]; }

NSWindow *bugle_settings_window(void) { return g_settings.window; }

/// Whether any window of the app shows unsaved changes (the dot in its
/// close button). Main thread only.
int32_t bugle_unsaved_window(void) {
    // A window in the Dock does not count as visible.
    for (NSWindow *w in NSApp.windows) if ((w.isVisible || w.isMiniaturized) && w.isDocumentEdited) return 1;
    return 0;
}

// ---------------------------------------------------------------------------
// Smoke test
// ---------------------------------------------------------------------------

static void say_clipped(NSView *v, NSView *root, NSMutableArray *out) {
    if (v.isHiddenOrHasHiddenAncestor) return;
    if ([v isKindOfClass:NSControl.class] && ![v isKindOfClass:NSSlider.class] && ![v isKindOfClass:NSImageView.class]) {
        NSRect inRoot = [v convertRect:v.bounds toView:root];
        NSString *what = [v isKindOfClass:NSButton.class] ? ((NSButton *)v).title : ((NSControl *)v).stringValue;
        // A folder's path may be cut in the middle; nothing else may.
        BOOL cuts = [v isKindOfClass:NSTextField.class] && ((NSTextField *)v).lineBreakMode == NSLineBreakByTruncatingMiddle;
        NSSize need = v.intrinsicContentSize;
        BOOL narrow = !cuts && need.width > 0 && NSWidth(v.frame) + 1.5 < need.width;
        BOOL low = need.height > 0 && NSHeight(v.frame) + 1.5 < need.height;
        if (narrow || low || !NSContainsRect(NSInsetRect(root.bounds, -0.5, -0.5), inRoot)) {
            [out addObject:[NSString stringWithFormat:@"%@ %@ needs %@", what, NSStringFromRect(inRoot), NSStringFromSize(need)]];
        }
    }
    for (NSView *s in v.subviews) say_clipped(s, root, out);
}

static void find_buttons(NSView *v, NSMutableDictionary *out) {
    if (v.isHiddenOrHasHiddenAncestor) return;
    if ([v isKindOfClass:NSButton.class] && v.identifier.length) {
        NSRect f = [v convertRect:v.bounds toView:nil];
        out[v.identifier] = @{ @"title" : ((NSButton *)v).title, @"enabled" : [NSNumber numberWithBool:((NSButton *)v).enabled], @"x" : @(NSMidX(f)), @"y" : @(NSMidY(f)) };
    }
    for (NSView *s in v.subviews) find_buttons(s, out);
}

/// What the window shows, as malloc'd JSON (free with bugle_free): {
/// "section", "title", "banner", "frame", "clipped": [ views cut off or outside the
/// window ], "rows": { id: { "value", "enabled", "hidden", "warning", "x",
/// "y" (the control's centre in the window) } } }. NULL when closed. Main
/// thread only.
char *bugle_settings_smoke_read(void) {
    @autoreleasepool {
        BugleSettings *s = g_settings;
        if (!s) return NULL;
        NSMutableDictionary *rows = [NSMutableDictionary dictionary];
        for (BugleRow *r in s.current.rows) {
            if (!r.rowId.length) continue;
            NSString *value = r.text.stringValue ?: @"";
            if ([r.kind isEqualToString:@"check"]) value = ((NSButton *)r.control).state == NSControlStateValueOn ? @"true" : @"false";
            if ([r.kind isEqualToString:@"popup"]) value = ((NSPopUpButton *)r.control).selectedItem.representedObject ?: @"";
            if ([r.kind isEqualToString:@"slider"]) value = ((NSSlider *)r.control).stringValue;
            if ([r.kind isEqualToString:@"shortcut"]) value = ((BugleShortcutButton *)r.control).shown ?: @"";
            NSView *at = r.control ?: r.view;
            NSRect f = [at convertRect:at.bounds toView:nil];
            rows[r.rowId] = @{
                @"value" : value,
                @"enabled" : [NSNumber numberWithBool:!r.control || r.control.enabled],
                @"hidden" : [NSNumber numberWithBool:r.gridRow.hidden],
                @"warning" : r.warningBox.hidden ? @"" : (r.warning.stringValue ?: @""),
                @"x" : @(NSMidX(f)),
                @"y" : @(NSMidY(f)),
            };
        }
        NSMutableArray *clipped = [NSMutableArray array];
        [s.window.contentView layoutSubtreeIfNeeded];
        say_clipped(s.current.view, s.window.contentView, clipped);
        NSMutableDictionary *buttons = [NSMutableDictionary dictionary];
        find_buttons(s.current.view, buttons);
        NSDictionary *d = @{
            @"buttons" : buttons,
            @"banner" : s.current.banner.hidden ? @"" : s.current.bannerText.stringValue,
            @"section" : s.current.ident ?: @"",
            @"title" : s.window.title ?: @"",
            @"frame" : NSStringFromRect(s.window.frame),
            @"clipped" : clipped,
            @"rows" : rows,
        };
        NSData *json = [NSJSONSerialization dataWithJSONObject:d options:0 error:nil];
        return strndup(json.bytes ?: "", json.length);
    }
}

/// Force the window's appearance: 0 as the system, 1 light, 2 dark.
void bugle_settings_smoke_appearance(int32_t which) {
    NSAppearanceName n = which == 1 ? NSAppearanceNameAqua : NSAppearanceNameDarkAqua;
    g_settings.window.appearance = which == 0 ? nil : [NSAppearance appearanceNamed:n];
}

// ---------------------------------------------------------------------------
// Around the window
// ---------------------------------------------------------------------------

static NSString *str(const char *s) { return s ? ([NSString stringWithUTF8String:s] ?: @"") : @""; }

/// A modal alert with up to three `buttons` (one per line, the first the
/// default); returns the index of the one pressed. Usable before the event
/// loop runs. Main thread only.
int32_t bugle_alert(const char *title, const char *message, const char *buttons) {
    if (![NSThread isMainThread]) return -1;
    @autoreleasepool {
        // Not yet done by the event loop when the app cannot start.
        if (NSApp.activationPolicy == NSApplicationActivationPolicyProhibited) {
            [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        }
        NSAlert *a = [[NSAlert alloc] init];
        a.alertStyle = NSAlertStyleWarning;
        a.messageText = str(title);
        a.informativeText = str(message);
        for (NSString *b in [str(buttons) componentsSeparatedByString:@"\n"]) [a addButtonWithTitle:b];
        [NSApp activateIgnoringOtherApps:YES];
        // Before the event loop runs macOS ignores that; once the alert's own
        // loop does, it is heard.
        dispatch_async(dispatch_get_main_queue(), ^{
            [NSApp activateIgnoringOtherApps:YES];
            [a.window makeKeyAndOrderFront:nil];
        });
        return (int32_t)([a runModal] - NSAlertFirstButtonReturn);
    }
}

static __weak NSWindow *g_about;

/// The standard About panel, with `link` below the version.
void bugle_about_show(const char *version, const char *link) {
    if (![NSThread isMainThread]) return;
    @autoreleasepool {
        NSString *url = str(link);
        NSMutableParagraphStyle *p = [[NSMutableParagraphStyle alloc] init];
        p.alignment = NSTextAlignmentCenter;
        NSString *shown = [url stringByReplacingOccurrencesOfString:@"https://" withString:@""];
        NSAttributedString *credits = [[NSAttributedString alloc] initWithString:shown
                                                                      attributes:@{
                                                                          NSLinkAttributeName : [NSURL URLWithString:url] ?: url,
                                                                          NSFontAttributeName : [NSFont systemFontOfSize:NSFont.smallSystemFontSize],
                                                                          NSParagraphStyleAttributeName : p,
                                                                      }];
        NSArray<NSWindow *> *before = NSApp.windows;
        [NSApp activateIgnoringOtherApps:YES];
        [NSApp orderFrontStandardAboutPanelWithOptions:@{
            NSAboutPanelOptionApplicationName : @"Bugle",
            NSAboutPanelOptionApplicationVersion : str(version),
            // The build number in brackets, the same again.
            NSAboutPanelOptionVersion : @"",
            NSAboutPanelOptionCredits : credits,
        }];
        // The same panel every time; AppKit does not name it.
        for (NSWindow *w in NSApp.windows) if (!g_about && w.isVisible && ![before containsObject:w]) g_about = w;
    }
}

/// Smoke test: whether the About panel is on screen; closes it with `close`.
int32_t bugle_about_smoke(int32_t close) {
    NSWindow *w = g_about;
    if (!w.isVisible) return 0;
    if (close) [w close];
    return 1;
}

/// Open `url` with its default handler; 0 when nothing took it.
int32_t bugle_open_url(const char *url) {
    @autoreleasepool {
        NSURL *u = [NSURL URLWithString:str(url)];
        return u && [NSWorkspace.sharedWorkspace openURL:u] ? 1 : 0;
    }
}

/// Put a secret on the clipboard, marked so clipboard managers leave it out
/// of their history (nspasteboard.org).
int32_t bugle_clipboard_write_secret(const char *text) {
    @autoreleasepool {
        NSPasteboard *pb = NSPasteboard.generalPasteboard;
        [pb clearContents];
        BOOL ok = [pb setString:str(text) forType:NSPasteboardTypeString];
        [pb setString:@"" forType:@"org.nspasteboard.ConcealedType"];
        return ok ? 1 : 0;
    }
}

/// Ask macOS for the microphone (its prompt shows once per app). Only from
/// the bundle: without a usage string macOS kills the process that asks.
void bugle_microphone_request(void) {
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted){}];
}

/// 1 when another app's window shows its title in the window list, which
/// macOS allows only with Screen Recording access. Unlike the preflight call,
/// whose answer a running process may keep, this follows the setting.
int32_t bugle_other_window_titles_visible(void) {
    @autoreleasepool {
        NSArray *ws = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListExcludeDesktopElements, kCGNullWindowID));
        pid_t me = getpid();
        for (NSDictionary *w in ws) {
            if ([w[(id)kCGWindowOwnerPID] intValue] == me || [w[(id)kCGWindowLayer] intValue] != 0) continue;
            NSString *name = w[(id)kCGWindowName];
            if (name.length) return 1;
        }
        return 0;
    }
}

/// How many items of the NSMenu `menu` show a key; removes the keys with
/// `clear`. (muda's `set_accelerator(None)` leaves an item's key in place.)
/// Main thread only.
int32_t bugle_menu_keys(void *menu, int32_t clear) {
    int32_t n = 0;
    for (NSMenuItem *i in ((__bridge NSMenu *)menu).itemArray) {
        if (i.keyEquivalent.length == 0) continue;
        n++;
        if (clear) i.keyEquivalent = @"";
    }
    return n;
}

/// The enabled system-wide shortcuts (System Settings → Keyboard) as pairs of
/// key code and Carbon modifiers, at most `cap` pairs into `out`; returns how
/// many there are.
int32_t bugle_system_shortcuts(uint32_t *out, int32_t cap) {
    @autoreleasepool {
        CFArrayRef raw = NULL;
        if (CopySymbolicHotKeys(&raw) != noErr || !raw) return 0;
        NSArray *all = CFBridgingRelease(raw);
        int32_t n = 0;
        for (NSDictionary *d in all) {
            if (![d isKindOfClass:NSDictionary.class] || ![d[(__bridge id)kHISymbolicHotKeyEnabled] boolValue]) continue;
            uint32_t code = [d[(__bridge id)kHISymbolicHotKeyCode] unsignedIntValue];
            uint32_t mods = [d[(__bridge id)kHISymbolicHotKeyModifiers] unsignedIntValue];
            // An entry without a key (0xffff) cannot clash.
            if (code >= 0x80) continue;
            if (n < cap) {
                out[2 * n] = code;
                out[2 * n + 1] = mods;
            }
            n++;
        }
        return n;
    }
}

/// What key `code` prints with the current keyboard layout, upper-cased, as
/// UTF-8 into `out`; 0 when it prints nothing. Main thread only (the text
/// input calls assert it).
int32_t bugle_key_label(uint16_t code, char *out, size_t cap) {
    if (![NSThread isMainThread] || cap == 0) return 0;
    @autoreleasepool {
        TISInputSourceRef src = TISCopyCurrentKeyboardLayoutInputSource();
        if (!src) return 0;
        CFDataRef data = TISGetInputSourceProperty(src, kTISPropertyUnicodeKeyLayoutData);
        UniChar chars[4];
        UniCharCount n = 0;
        UInt32 dead = 0;
        OSStatus st = !data ? -1
                            : UCKeyTranslate((const UCKeyboardLayout *)CFDataGetBytePtr(data), code, kUCKeyActionDisplay, 0, LMGetKbdType(),
                                             kUCKeyTranslateNoDeadKeysMask, &dead, 4, &n, chars);
        CFRelease(src);
        if (st != noErr || n == 0) return 0;
        NSString *s = [[NSString stringWithCharacters:chars length:n] uppercaseString];
        if ([s stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length == 0) return 0;
        strlcpy(out, s.UTF8String ?: "", cap);
        return 1;
    }
}

/// 1 when the app runs from a place it will not stay: a mounted disk image,
/// or the random folder macOS runs a quarantined download from.
int32_t bugle_temporary_location(void) {
    NSString *p = NSBundle.mainBundle.bundlePath;
    if ([p containsString:@"/AppTranslocation/"]) return 1;
    if (![p hasPrefix:@"/Volumes/"]) return 0;
    // An external drive is a fine home; an image is read-only.
    NSNumber *readOnly = nil;
    [NSBundle.mainBundle.bundleURL getResourceValue:&readOnly forKey:NSURLVolumeIsReadOnlyKey error:nil];
    return readOnly.boolValue ? 1 : 0;
}
