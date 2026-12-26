// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Windows' own box for picking one folder. In C++ like the other COM parts
// (see video.cpp).

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <shobjidl.h>

// 1: `out` holds the folder. 0: closed without picking. -1: it didn't open,
// or the folder isn't a place on a disk. COM is set up by the caller.
extern "C" int lantern_pick_folder(HWND owner, const wchar_t *title, wchar_t *out, unsigned room) {
    IFileOpenDialog *box = nullptr;
    if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&box)))) return -1;
    int answer = -1;
    DWORD how = 0;
    if (SUCCEEDED(box->GetOptions(&how)) &&
        SUCCEEDED(box->SetOptions(how | FOS_PICKFOLDERS | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_PATHMUSTEXIST))) {
        box->SetTitle(title);
        HRESULT r = box->Show(owner);
        IShellItem *item = nullptr;
        if (r == HRESULT_FROM_WIN32(ERROR_CANCELLED)) {
            answer = 0;
        } else if (SUCCEEDED(r) && SUCCEEDED(box->GetResult(&item))) {
            wchar_t *path = nullptr;
            if (SUCCEEDED(item->GetDisplayName(SIGDN_FILESYSPATH, &path))) {
                unsigned n = lstrlenW(path);
                if (n > 0 && n < room) {
                    lstrcpynW(out, path, room);
                    answer = 1;
                }
                CoTaskMemFree(path);
            }
            item->Release();
        }
    }
    box->Release();
    return answer;
}
