#!/bin/bash
# The published Linux packages on a small desktop: the .deb installed over the one before it and
# started from the menu by name, then the AppImage. Saves pictures of the whole screen. Meant for a
# throwaway Ubuntu computer (looks.yml).
#   linux_desktop.sh OLD.deb NEW.deb NEW.AppImage PICTURES
# Needs: xvfb xfce4-session xfwm4 xfce4-panel xfdesktop4 xfce4-appfinder xdotool imagemagick
set -euo pipefail
old=$(realpath "$1") new=$(realpath "$2") image=$(realpath "$3")
mkdir -p "$4"; pictures=$(realpath "$4")
export DISPLAY=:9

shot() { import -window root "$pictures/linux-$1.png"; echo "picture: $1"; }
window() { # waits until a window of the app is there, or fails with a picture
  for _ in $(seq 60); do xdotool search --onlyvisible --name '^CAD Lifeboat$' >/dev/null 2>&1 && { sleep 4; return; }; sleep 1; done
  shot no-window; echo "CAD Lifeboat showed no window"; exit 1
}
from_menu() { # NAME: finds the app in the menu by its name, and starts it there
  xfce4-appfinder >/dev/null 2>&1 &
  sleep 4; xdotool type --delay 60 lifeboat; sleep 2; shot "$1-menu"
  xdotool key Return; window; shot "$1"
}
quit() { pkill -x "$1" || true; sleep 2; }

Xvfb :9 -screen 0 1440x900x24 -nolisten tcp >/dev/null 2>&1 &
sleep 2
dbus-launch --exit-with-session xfce4-session >/dev/null 2>&1 &
sleep 10

sudo apt-get install -y "$old" >/dev/null
from_menu old-version
quit lifeboat
sudo apt-get install -y "$new" >/dev/null
from_menu new-version
quit lifeboat
sudo apt-get remove -y cad-lifeboat >/dev/null
test ! -e /usr/bin/lifeboat

chmod +x "$image"
APPIMAGE_EXTRACT_AND_RUN=1 "$image" >/dev/null 2>&1 &
window; shot appimage
quit lifeboat
