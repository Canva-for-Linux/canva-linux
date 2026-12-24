// SPDX-License-Identifier: GPL-3.0-or-later
/* A macOS library that the manager loads into Canva's main process. It corrects how Darling's AppKit shows the menu:
 *  - a menu that is replaced while the window is open was not drawn: "Electron", Chromium's placeholder, stayed;
 *  - the first menu has the application's name, as in the menu bar of macOS;
 *  - while no window is open, no menu bar is laid over the top of the desktop.
 * No headers of an SDK are needed, so everything used is declared here. */
#include <stddef.h>

typedef struct objc_object *id;
typedef struct objc_class *Class;
typedef struct objc_selector *SEL;
typedef struct objc_method *Method;
typedef void (*IMP)(void);
typedef signed char BOOL;
typedef struct { double x, y, width, height; } Rect; /* passed as NSRect is: in memory */

extern Class objc_getClass(const char *);
extern SEL sel_registerName(const char *);
extern Method class_getInstanceMethod(Class, SEL);
extern IMP method_getImplementation(Method);
extern IMP method_setImplementation(Method, IMP);
extern void objc_msgSend(void);
extern int unsetenv(const char *);

#define SEND(type, ...) ((type (*)(__VA_ARGS__))objc_msgSend)

static id (*view_init)(id, SEL, Rect, id);
static void (*view_set_menu)(id, SEL, id);
static BOOL (*bar_wanted_by_appkit)(id, SEL);

static id string(const char *text)
{
	return SEND(id, Class, SEL, const char *)(objc_getClass("NSString"), sel_registerName("stringWithUTF8String:"), text);
}

static id application_name(void)
{
	id bundle = SEND(id, Class, SEL)(objc_getClass("NSBundle"), sel_registerName("mainBundle"));
	SEL info = sel_registerName("objectForInfoDictionaryKey:");
	id name = SEND(id, id, SEL, id)(bundle, info, string("CFBundleDisplayName"));
	return name ? name : SEND(id, id, SEL, id)(bundle, info, string("CFBundleName"));
}

static id init_with_name(id self, SEL cmd, Rect frame, id menu)
{
	self = view_init(self, cmd, frame, menu);
	if (self)
		SEND(void, id, SEL, id)(self, sel_registerName("setApplicationName:"), application_name());
	return self;
}

static void set_menu(id self, SEL cmd, id menu)
{
	view_set_menu(self, cmd, menu);
	SEND(void, id, SEL, BOOL)(self, sel_registerName("setNeedsDisplay:"), 1);
}

static BOOL is(id object, const char *question)
{
	return SEND(BOOL, id, SEL)(object, sel_registerName(question));
}

/* Where windows have no room for the menu, it is along the top of the screen: only as long as there is a window. */
static BOOL bar_wanted(id self, SEL cmd)
{
	if (!bar_wanted_by_appkit(self, cmd))
		return 0;
	id app = SEND(id, Class, SEL)(objc_getClass("NSApplication"), sel_registerName("sharedApplication"));
	id windows = SEND(id, id, SEL)(app, sel_registerName("windows"));
	unsigned long count = SEND(unsigned long, id, SEL)(windows, sel_registerName("count"));
	for (unsigned long i = 0; i < count; i++) {
		id window = SEND(id, id, SEL, unsigned long)(windows, sel_registerName("objectAtIndex:"), i);
		if (is(window, "isVisible") && is(window, "canBecomeMainWindow"))
			return 1;
	}
	return 0;
}

__attribute__((constructor)) static void start(void)
{
	unsetenv("DYLD_INSERT_LIBRARIES"); /* the processes for web pages and graphics have no menu */
	/* What another build of Darling does not have is left alone. The originals are set first: windows may be made on
	 * another thread. */
	Class view = objc_getClass("NSMainMenuView");
	Method init = view ? class_getInstanceMethod(view, sel_registerName("initWithFrame:menu:")) : NULL;
	Method set = view ? class_getInstanceMethod(view, sel_registerName("setMenu:")) : NULL;
	if (init && set && class_getInstanceMethod(view, sel_registerName("setApplicationName:"))) {
		*(IMP *)&view_set_menu = method_getImplementation(set);
		*(IMP *)&view_init = method_getImplementation(init);
		method_setImplementation(set, (IMP)set_menu);
		method_setImplementation(init, (IMP)init_with_name);
	}
	Class bar = objc_getClass("NSMenuBarController");
	Method wanted = bar ? class_getInstanceMethod(bar, sel_registerName("barWantedWhileActive")) : NULL;
	if (wanted) {
		*(IMP *)&bar_wanted_by_appkit = method_getImplementation(wanted);
		method_setImplementation(wanted, (IMP)bar_wanted);
	}
}
