// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A pretend desktop with two screens, for app/src/x11.rs: a blue one, LEFT,
// and a red one, RIGHT. After the seconds given, LEFT goes away and RIGHT
// moves to its place, all at once. Build: gcc xmon.c -lX11 -l:libXrandr.so.2
#include <X11/Xlib.h>
#include <stdlib.h>
#include <unistd.h>

// From Xrandr's documentation, so its header isn't needed.
typedef struct {
  Atom name;
  Bool primary, automatic;
  int noutput, x, y, width, height, mwidth, mheight;
  XID *outputs;
} XRRMonitorInfo;
XRRMonitorInfo *XRRGetMonitors(Display *, Window, Bool, int *);
void XRRSetMonitor(Display *, Window, XRRMonitorInfo *);
void XRRDeleteMonitor(Display *, Window, Atom);

static Window part(Display *d, int x, unsigned long color) {
  XSetWindowAttributes a = {.override_redirect = True, .background_pixel = color};
  Window w = XCreateWindow(d, DefaultRootWindow(d), x, 0, 600, 400, 0, CopyFromParent, InputOutput, CopyFromParent, CWOverrideRedirect | CWBackPixel, &a);
  XMapRaised(d, w);
  return w;
}

// The server keeps only one screen without a real output, so LEFT gets the
// pretend display's.
static void screen(Display *d, const char *name, int x, XID *out) {
  XRRMonitorInfo m = {.name = XInternAtom(d, name, False), .x = x, .width = 600, .height = 400, .mwidth = 100, .mheight = 60, .noutput = out ? 1 : 0, .outputs = out};
  XRRSetMonitor(d, DefaultRootWindow(d), &m);
}

int main(int n, char **v) {
  Display *d = XOpenDisplay(NULL);
  if (!d) return 1;
  part(d, 0, 0x0000ff);
  Window right = part(d, 600, 0xff0000);
  int count = 0;
  XRRMonitorInfo *m = XRRGetMonitors(d, DefaultRootWindow(d), True, &count);
  if (count < 1 || m[0].noutput < 1) return 1;
  screen(d, "LEFT", 0, m[0].outputs);
  screen(d, "RIGHT", 600, NULL);
  XSync(d, False);
  usleep((useconds_t)((n > 1 ? atof(v[1]) : 2) * 1e6));
  // A game asks for another size first.
  XRRMonitorInfo less = {.name = XInternAtom(d, "LEFT", False), .width = 400, .height = 300, .mwidth = 100, .mheight = 60, .noutput = 1, .outputs = m[0].outputs};
  XGrabServer(d);
  XRRDeleteMonitor(d, DefaultRootWindow(d), less.name);
  XRRSetMonitor(d, DefaultRootWindow(d), &less);
  XUngrabServer(d);
  XSync(d, False);
  usleep(300000);
  XGrabServer(d);
  XRRDeleteMonitor(d, DefaultRootWindow(d), XInternAtom(d, "LEFT", False));
  XRRDeleteMonitor(d, DefaultRootWindow(d), XInternAtom(d, "RIGHT", False));
  screen(d, "RIGHT", 0, NULL);
  XRaiseWindow(d, right);
  XMoveWindow(d, right, 0, 0);
  XUngrabServer(d);
  XSync(d, False);
  sleep(2);
  XRRDeleteMonitor(d, DefaultRootWindow(d), XInternAtom(d, "RIGHT", False));
  XSync(d, False);
  return 0;
}
