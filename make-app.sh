#!/bin/sh
# Builds Damru and puts it in ~/Applications as an app with its icon, to open from Launchpad,
# Spotlight or the Dock:   sh make-app.sh
# For a disk image: sh make-dmg.sh
set -e
cd "$(dirname "$0")"
sh macos/bundle.sh
app=target/Damru.app

# The one that's open is closed first, by either name: two at once would write over each other.
for name in damru flick; do
    if pkill -x "$name" 2>/dev/null; then sleep 2; fi
done
mkdir -p "$HOME/Applications"
# It was called Flick at first: that app is put away in target/, not as an app any more.
if [ -d "$HOME/Applications/Flick.app" ]; then
    rm -rf target/flick-app-old
    mv "$HOME/Applications/Flick.app" target/flick-app-old
    echo "The old Flick app is in $PWD/target/flick-app-old. If it's in the Dock, drag it out."
fi
rm -rf target/Flick.app "$HOME/Applications/Damru.app"
# Moved, so Spotlight finds one and not two.
mv "$app" "$HOME/Applications/Damru.app"
echo "Damru is in ~/Applications. Opening it; to keep it in the Dock, right-click its icon there."
open "$HOME/Applications/Damru.app"
