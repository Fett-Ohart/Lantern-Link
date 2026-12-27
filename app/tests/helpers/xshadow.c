// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// For app/src/x11.rs: a green window called Shadow with a black shadow it
// draws itself, as GNOME's apps do. It's minimized after two seconds, and
// goes after two more. Build: gcc xshadow.c -lX11
#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <unistd.h>

int main(void) {
  Display *d = XOpenDisplay(NULL);
  if (!d) return 1;
  Window root = DefaultRootWindow(d);
  Window w = XCreateSimpleWindow(d, root, 100, 100, 350, 260, 0, 0, 0x000000);
  XCreateSimpleWindow(d, w, 20, 25, 300, 200, 0, 0, 0x00ff00);
  XStoreName(d, w, "Shadow");
  long edge[4] = {20, 30, 25, 35};
  XChangeProperty(d, w, XInternAtom(d, "_GTK_FRAME_EXTENTS", False), XA_CARDINAL, 32, PropModeReplace, (unsigned char *)edge, 4);
  // Without a window manager nobody else keeps this list.
  XChangeProperty(d, root, XInternAtom(d, "_NET_CLIENT_LIST", False), XA_WINDOW, 32, PropModeReplace, (unsigned char *)&w, 1);
  XMapSubwindows(d, w);
  XMapWindow(d, w);
  XSync(d, False);
  sleep(2);
  XUnmapWindow(d, w);
  XSync(d, False);
  sleep(2);
  XCloseDisplay(d);
  return 0;
}
