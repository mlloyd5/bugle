// Open at Login for Bugle.app through SMAppService.mainAppService.
//
// Kept apart from shim.m: it only means something when the process runs from
// an app bundle, and it is the only user of ServiceManagement. Bindings live
// in src/login_item.rs. SMAppService is macOS 13, the deployment target, so
// no availability checks are needed (and `@available` would not link; see
// the note in shim.m).

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <ServiceManagement/ServiceManagement.h>
#include <string.h>

/// 1 when the process runs from a `.app` bundle with a bundle identifier.
int bugle_running_in_app_bundle(void) {
    NSBundle *b = NSBundle.mainBundle;
    return (b.bundleIdentifier != nil && [b.bundlePath.pathExtension isEqualToString:@"app"]) ? 1 : 0;
}

/// The bundle identifier when the process runs from a `.app` bundle (free
/// with bugle_free), else NULL.
char *bugle_bundle_id(void) {
    @autoreleasepool {
        return bugle_running_in_app_bundle() ? strdup(NSBundle.mainBundle.bundleIdentifier.UTF8String) : NULL;
    }
}

/// 1 when another process of this login session runs a copy of this app: the
/// same bundle identifier and executable name (the `bugle` command inside the
/// bundle shares the identifier), from any location, launched before this one.
int bugle_other_copy_running(void) {
    @autoreleasepool {
        NSString *ident = NSBundle.mainBundle.bundleIdentifier;
        if (!ident) return 0;
        NSRunningApplication *me = NSRunningApplication.currentApplication;
        NSString *name = NSBundle.mainBundle.executableURL.lastPathComponent;
        for (NSRunningApplication *app in [NSRunningApplication runningApplicationsWithBundleIdentifier:ident]) {
            if (app.processIdentifier == me.processIdentifier || app.terminated) continue;
            if (![app.executableURL.lastPathComponent isEqualToString:name]) continue;
            // Two copies started together must not both give way.
            if (app.launchDate && me.launchDate && [app.launchDate compare:me.launchDate] == NSOrderedDescending) continue;
            return 1;
        }
        return 0;
    }
}

/// SMAppServiceStatus of the main app: 0 not registered, 1 enabled,
/// 2 requires approval, 3 not found.
/// Can be called from any thread.
int bugle_login_item_status(void) {
    @autoreleasepool {
        return (int)SMAppService.mainAppService.status;
    }
}

/// Registers (enabled != 0) or unregisters the app as a login item. Returns
/// the new status, or -1 with a malloc'd message in *err (free with bugle_free).
int bugle_login_item_set(int enabled, char **err) {
    if (err) *err = NULL;
    SMAppService *svc = SMAppService.mainAppService;
    NSError *e = nil;
    BOOL ok = enabled ? [svc registerAndReturnError:&e] : [svc unregisterAndReturnError:&e];
    if (!ok) {
        if (err) {
            const char *u = (e.localizedDescription ?: @"login item request failed").UTF8String;
            *err = strdup(u ? u : "login item request failed");
        }
        return -1;
    }
    return (int)svc.status;
}

/// Opens System Settings → General → Login Items.
void bugle_login_item_open_settings(void) {
    [SMAppService openSystemSettingsLoginItems];
}
