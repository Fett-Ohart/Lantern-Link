// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// Test windows for src/x11.rs (see its a_real_window test): build with
// `gcc -o xwin xwin.c -lX11`, run on a pretend screen (Xvfb).
#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <stdlib.h>
int main(int c,char**v){int secs=c>1?atoi(v[1]):20;Display*d=XOpenDisplay(0);Window r=DefaultRootWindow(d);
Window w=XCreateSimpleWindow(d,r,100,80,400,300,0,0,0x2060a0);Window o=XCreateSimpleWindow(d,r,150,120,200,200,0,0,0x00ff00);
Atom nm=XInternAtom(d,"_NET_WM_NAME",0),u=XInternAtom(d,"UTF8_STRING",0),cl=XInternAtom(d,"_NET_CLIENT_LIST",0);
XChangeProperty(d,w,nm,u,8,0,(unsigned char*)"Test \xe2\x80\xae" "window",14);
XMapWindow(d,w);XMapRaised(d,o);Window l[2]={w,o};XChangeProperty(d,r,cl,XA_WINDOW,32,0,(unsigned char*)l,2);
GC g=XCreateGC(d,w,0,0);for(int i=0;i<secs*50;i++){XSetForeground(d,g,0x2060a0);XFillRectangle(d,w,g,0,0,800,800);XSetForeground(d,g,0xffcc00);XFillRectangle(d,w,g,(i*4)%300,50,60,60);
 if(i==secs*25)XResizeWindow(d,w,500,360);XSync(d,0);usleep(20000);}
XDestroyWindow(d,w);XSync(d,0);usleep(500000);return 0;}
