#!/usr/bin/env bash
# Install or update Seiza on Arch, with its optional programs.
# The package list lives in packaging/arch/PKGBUILD only.
set -euo pipefail
{ # read the whole script before running: git pull may replace this file
cd "$(dirname "$(readlink -f "$0")")/packaging/arch"

if pacman -Q seiza-git &>/dev/null; then
	echo "Welcome back! Updating Seiza..."
	git pull --ff-only --autostash || echo "Could not update this folder, using it as it is."
else
	echo "Hi, I'm Seiza! Installing..."
fi

sudo pacman -S --needed git base-devel
makepkg -sif
# makepkg writes the built version into PKGBUILD; put it back so the next pull is clean
sed -i 's/^pkgver=.*/pkgver=r1.0000000/' PKGBUILD

source ./PKGBUILD
repo=() other=()
for dep in "${optdepends[@]}"; do
	name=${dep%%:*}
	if pacman -Si "$name" &>/dev/null; then repo+=("$name"); else other+=("$name"); fi
done
sudo pacman -S --needed "${repo[@]}"
if ((${#other[@]})); then
	echo "Not in the pacman repositories, install from the AUR if you want them: ${other[*]}"
fi
exit
}
