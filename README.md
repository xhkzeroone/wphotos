# wphotos

Windows 11 style photo viewer for Linux (KDE Plasma 6 on Wayland first), built on
[`w11ui`](https://github.com/xhkzeroone/w11ui) + egui, with the
[`image`](https://crates.io/crates/image) crate for decoding, [`resvg`](https://crates.io/crates/resvg)
for SVG and [`kamadak-exif`](https://crates.io/crates/kamadak-exif) for camera data. Every photo
is a tab in the title bar, like the other w11ui apps. The binary is `wphotos`.

![A photo with the filmstrip of its folder](docs/screenshots/main.png)

| File information and EXIF | Right-click menu |
| --- | --- |
| ![Info panel](docs/screenshots/info.png) | ![Context menu over an animated GIF](docs/screenshots/context-menu.png) |
| **Open with another app** | **Tabs, Vietnamese interface** |
| ![Open with](docs/screenshots/open-with.png) | ![Three tabs in Vietnamese](docs/screenshots/tabs-vi.png) |
| **Delete asks first** | **About** |
| ![Move to the Trash?](docs/screenshots/delete-vi.png) | ![About window](docs/screenshots/about.png) |

```sh
git clone --recursive https://github.com/xhkzeroone/wphotos.git   # w11ui is a submodule
cd wphotos
cargo run --release -- ~/Pictures/photo.jpg
./install.sh                     # install for this user (~/.local/bin/wphotos, menu entry, icon)
```

In an existing clone, `git submodule update --init` fetches `w11ui/`.

Command line: `wphotos [FILE|FOLDER…]`. When a window is already open, the photos open in it as
new tabs (in the window used last). That window is brought to the front; when it cannot be (on Wayland, started without an activation token, e.g. from a terminal), a new window opens instead. `wphotos` without arguments, or `wphotos --new-window`,
opens a new window. A folder opens its first photo.

`install.sh` adds wphotos to the *Open With* list of image files but does not make it the
default app. To make it the default, for example for JPEG and PNG:

```sh
xdg-mime default wphotos.desktop image/jpeg image/png
```

## Features
- PNG, JPEG, GIF, WebP, AVIF, BMP, ICO, TIFF and SVG. Animated GIF, WebP and APNG play. JPEG / TIFF /
  WebP photos are turned the way the camera's EXIF orientation says.
- Zoom: Ctrl + / Ctrl −, Ctrl + mouse wheel or a touchpad pinch (around the pointer), *Fit to
  window* (Ctrl+0), *Actual size* (Ctrl+1); double-click switches between the two. Drag to move
  a photo larger than the window; the wheel moves it too.
- ← / → (or Page Up / Page Down, or the buttons on the sides) go to the previous / next photo
  of the folder, Home / End to the first / last one. The filmstrip at the bottom shows the
  folder; click a photo to show it. Photos next to the current one are decoded ahead.
- Rotate left / right (Ctrl+L, Ctrl+R).
- Edit (Ctrl+E), as in the Photos app of Windows 11: **Crop** (drag the frame or its corners;
  free or a fixed aspect ratio), rotate and flip; **Adjustment**: brightness, exposure,
  contrast, highlights, shadows, vignette, saturation, warmth, tint; **Filter**: ten looks with
  an intensity slider. Undo / Redo (Ctrl+Z, Ctrl+Y), *Save* over the file (Ctrl+S) or *Save as
  copy* next to it (Ctrl+Shift+S, `photo (edited).jpg`). Still photos only (not SVG or
  animations).
- Full screen (F11), and a slideshow (F5) through the folder; Esc leaves both.
- File information (I, or Alt+Enter): size in pixels, type, file size, modified date, folder;
  from the EXIF data the date taken, camera, lens, exposure, aperture, ISO, focal length and
  location.
- Copy the photo (Ctrl+C) or its path (Ctrl+Shift+C), open its folder with the photo selected,
  *Open with* another installed app, Delete (moves it to the Trash, after asking; the question
  can be turned off), then shows the next photo.
- Drop photos or folders on the window to open them.
- "+" opens a new tab with the start page: the Open button, the photos opened lately and the
  newest photos of the Pictures folder (click one to see it).
- Tabs can be dragged to another wphotos window, or out of the window to get a window of
  their own.
- A photo changed on disk is shown again; a folder that changes updates the filmstrip.
- English and Vietnamese (View › Language); Plasma's Global Menu when it is on, KDE accent
  colour, light or dark like the system.

## Keyboard

| Keys | |
| --- | --- |
| ← → / Page Up, Page Down | Previous / next photo |
| Home / End | First / last photo |
| Ctrl + / Ctrl − / Ctrl + wheel | Zoom |
| Ctrl+0 / Ctrl+1 | Fit to window / actual size |
| Ctrl+L / Ctrl+R | Rotate left / right |
| Ctrl+E | Edit: then Ctrl+Z / Ctrl+Y undo / redo, Ctrl+S save, Ctrl+Shift+S save as copy, Esc close |
| I, Alt+Enter | File information |
| F11 / F5 / Esc | Full screen / slideshow / leave them |
| Ctrl+C / Ctrl+Shift+C | Copy the photo / its path |
| Delete | Move to the Trash |
| Ctrl+O, Ctrl+Shift+N | Open, new window |
| Ctrl+W, Ctrl+Shift+W | Close the tab, the window |
| Ctrl+Tab, Ctrl+Page Up/Down | Next / previous tab |

## Notes
- Rotating turns the photo on the screen; the file is not changed (rotate in Edit to save it).
- Saving an edit writes the pixels only: the EXIF data (camera, date taken, location) is not
  kept in the file written. JPEG is written at quality 92.
- Photos larger than the GPU's texture limit (often 8192 or 16384 pixels) are scaled down for
  the screen; the info panel shows the real size, and Copy copies the full-size photo.
- Settings are in `~/.config/wphotos/settings.json`, the photos opened lately in
  `~/.config/wphotos/recent.json`.

## License
GPL-3.0-or-later.

## Live tile

On the Start screen of [wdock](https://github.com/xhkzeroone/wdock) (Start: full screen), the
Photos tile is a slideshow of up to five photos: the ones opened lately first, then the newest
in the Pictures folder, each with its folder's name. The dock gets small copies
(`~/.cache/wphotos/tile/`, 640 px), never the photos themselves. The tile is written when a
photo is opened, and by `wphotos --tile`, which the dock runs every hour (`X-W11-Tile`).

