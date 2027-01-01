# Lantern Link with PawOS

PawOS's Setup puts Lantern Link on a new PC by running this installer silently.
The program inside is the published Windows one, unchanged, with the licences
of everything in it and a note that says where its source code is.

Nothing starts by itself afterwards. Lantern Link opens its port only while it
is open, and it can be uninstalled like any other program.

```
makensis -DEXE=<the .exe from the release> -DLICENSES=<its LICENSES.txt> \
  -DTAG=windows-v1.0.0 -DVERSION=1.0.0 -DOUT=<the installer> installer.nsi
```

Give full paths. It needs NSIS 3.
