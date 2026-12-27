# Files

Lantern Link can send files from one paired PC to another, beside the sound
and the video. This is how it works and what it promises. The code is
`crates/lantern-link/src/files.rs`, the same in every program that uses the
Link core.

## What it promises

- **Nothing is saved without a yes.** Someone at the receiving PC presses
  Save, each time. The question says which PC asks, how many files and how
  big. It goes away by itself 15 seconds after the other PC stops asking.
- **A place that person knows.** Files go into the folder "Lantern Link" in
  that PC's Downloads. "Save somewhere else..." picks another folder for just
  these files, and the switch "Always put them there" keeps it. So does
  Settings, or the Other PCs page in Lantern Audio. The question is still asked every time. A picked folder that isn't there,
  on an unplugged disk say, is never made anew. The names come from the other PC, so they're cleaned first: a
  name can't lead to another folder, and names Windows can't use are changed.
- **Nothing is replaced.** When a file of that name is there, the new one
  gets a number, like "photo (2).jpg".
- **No half files.** A file has a ".part" name until all of it is there and
  its check sum fits. Stopped or broken files are deleted, and one that a
  crash or a power cut left is deleted at the next start, or with a later
  transfer to that folder. The program that writes one keeps it locked, so
  two programs on one PC leave each other's alone. If somebody renames the
  folder in the middle, an empty ".part" file can stay in it.
- **Only what was asked about.** The files that come must have the names and
  sizes the question had (as many as it could tell), or nothing is saved.
- **Nothing is opened.** Lantern Link never starts what came. Only save files
  you expect, as with any download. On Windows they're marked as coming from
  elsewhere, so Windows warns before it opens a program.
- **Always locked.** Files are sealed like the keys, at home too, also when
  "Lock the sound" is off. They go straight from one PC to the other, never
  through a server.
- **Sound and video come first.** Files take what the network has left.
- **No names on a shown screen.** While the PC that gets files shows its
  screen, a window or a camera to anyone, the card and the desktop's messages
  say "Someone wants to send you a file". Show tells the name and size, for
  those files only, until something is shown anew. It can't know when another
  program shares the screen.
- **What's sent stays private.** Names and folders are never in the problem
  report. It holds states and counts.

## What it can't do

- Folders: pack one into a .zip first. The window says so.
- More than one lot at a time each way. Each lot can hold up to 10,000 files.
- Go on after Lantern Link was closed. A break of the network of up to 10
  minutes is fine: files wait and go on by themselves.

Files don't depend on Pause or on which way the sound goes, but "Off" ends the
connection, and files with it.

A second press meant for a button that just went doesn't hit the one that took
its place: for 0.7 seconds after files come, go or end, presses on that PC's
card don't count.

## The way a file takes

All files of a lot are one long stream, cut into pieces of 1,120 bytes, so a
sealed packet fits everywhere. The packets have their own kind (18) and are
only taken sealed. The first byte says what one is:

| Message | From | Means |
| --- | --- | --- |
| Offer | sender | these files are waiting: count, size, the first names. Said again every half second until answered |
| Answer | receiver | asking, no, yes, or how it ended |
| Pieces | sender | a part of the stream |
| Came | receiver | what has come, and which pieces are missing |
| Stop | both | someone pressed Stop, or it can't go on |

- **Lost packets** are sent again: Came tells what's missing.
- **Speed.** The sender watches how long packets take. As soon as they start
  to wait in a queue somewhere (12 ms while sound or video moves, 35 ms
  otherwise) it slows down, before anything gets lost. Beside sound or
  video it also gets going in small steps, so its start isn't heard. Every 8 seconds it
  sends less for a moment, so its own queue runs empty and it learns again
  how long the way really takes.
- **Disks** are read and written on threads of their own, so a slow disk never
  holds up the sound. When the receiving disk can't keep up, the sender waits.
  It asks for the room first, and keeps 32 MB more free.
- **Older copies.** A copy that takes files says so in its pings (bit 4, see
  [LINK.md](LINK.md)). To others nothing is offered, and the card says that
  Lantern Link there needs an update.

## Tests

`cargo test --release -p lantern-link files` sends files through a pretend network
with lost, doubled and late packets and with breaks, on full and slow
disks, with names that try to leave the folder, and between two real Link
cores with sound playing.
