#!/bin/bash
# Runs a test script in a real GNOME session, on Wayland, with its tray and portals.
# It is in a virtual machine without network, which reads the programs of this computer and
# nothing else of it. In a mere sandbox, the services of this computer that look for graphical
# sessions, such as RustDesk, find that one and leave the one of the user.
# Usage: KERNEL=vmlinuz linux/gnome.sh SCRIPT. Needs gnome-shell, qemu-system-x86_64 and busybox.
# The kernel must be the running one, as a file that can be read; see scripts/isolated-network.sh.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
kernel=${KERNEL:-/boot/vmlinuz-$(uname -r)}
out="${TMPDIR:-/tmp}/tools-slint-gnome-$(id -u)"
rm -rf "$out"
mkdir -p "$out/work" "$out/root/bin" "$out/root/modules"
cp "$here"/*.py "$here/../../../packaging/tools-slint.desktop" "$out/work/"
cp "$1" "$out/work/" 2>/dev/null || true
strip -o "$out/work/tools-slint" "${PROGRAM:-$here/../../../target/release/tools-slint}"
cp -L "$(command -v busybox)" "$out/root/bin/"
modprobe --show-depends 9p > "$out/list"; modprobe --show-depends 9pnet_virtio >> "$out/list"; modprobe --show-depends overlay >> "$out/list"; modprobe --show-depends dummy >> "$out/list"
at=100
sed -n 's/^insmod \([^ ]*\).*/\1/p' "$out/list" | while read -r file; do
  at=$((at + 1))
  case "$file" in *.zst) zstd -qdc "$file" > "$out/root/modules/$at.ko" ;; *) cp "$file" "$out/root/modules/$at.ko" ;; esac
done

cat > "$out/root/init" <<'INIT'
#!/bin/busybox sh
for tool in $(/bin/busybox --list); do /bin/busybox ln -s busybox /bin/$tool 2>/dev/null; done
export PATH=/bin
mkdir -p /proc /sys /dev /new
mount -t proc none /proc; mount -t sysfs none /sys; mount -t devtmpfs none /dev
for module in /modules/*; do insmod $module 2>/dev/null; done
mount -t tmpfs none /new
cd /new; mkdir -p usr etc proc sys dev run tmp var/lib var/tmp work home/test layers/upper layers/etc layers/work
ln -s usr/bin bin; ln -s usr/sbin sbin; ln -s usr/lib lib; ln -s usr/lib64 lib64
options=trans=virtio,version=9p2000.L,msize=512000
mount -t 9p -o $options,ro,cache=loose usr usr
mount -t 9p -o $options,ro,cache=loose etc layers/etc
mount -t overlay -o lowerdir=layers/etc,upperdir=layers/upper,workdir=layers/work overlay etc
mount -t 9p -o $options work work
for each in proc sys dev; do mount --move /$each $each; done
mkdir -p dev/pts dev/shm; mount -t devpts none dev/pts; mount -t tmpfs none dev/shm
chmod 1777 tmp var/tmp dev/shm; chmod 666 dev/null dev/zero dev/random dev/urandom
echo "test:x:1000:1000:Test:/home/test:/bin/bash" > etc/passwd; echo "root:x:0:0:root:/root:/bin/bash" >> etc/passwd
echo "messagebus:x:101:101::/:/bin/false" >> etc/passwd
printf 'root:x:0:\ntest:x:1000:\nmessagebus:x:101:\n' > etc/group
cat proc/sys/kernel/random/uuid | tr -d - > etc/machine-id
ip link set lo up
# A network that goes nowhere, so that there is an address.
ip link add test0 type dummy; ip addr add 192.0.2.5/24 dev test0; ip link set test0 up; ip route add default dev test0
mkdir -p run/user/1000 tmp/.X11-unix tmp/.ICE-unix; chmod 700 run/user/1000; chmod 1777 tmp/.X11-unix tmp/.ICE-unix
chown -R 1000:1000 home/test run/user/1000
exec switch_root /new /usr/bin/setsid /bin/bash /work/start.sh
INIT
chmod +x "$out/root/init"

cat > "$out/work/start.sh" <<START
setpriv --reuid 1000 --regid 1000 --clear-groups env -i PATH=/usr/bin:/bin LANG=C.UTF-8 HOME=/home/test \
  XDG_RUNTIME_DIR=/run/user/1000 XDG_CONFIG_HOME=/home/test/.config XDG_CURRENT_DESKTOP=ubuntu:GNOME XDG_SESSION_TYPE=wayland \
  LIBGL_ALWAYS_SOFTWARE=1 __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=/work UI_ROOT=/home/test UI_WIDTH=1100 UI_HEIGHT=740 PROGRAM=/work/tools-slint \
  dbus-run-session -- bash /work/session.sh $(basename "$1") > /work/result.txt 2> /work/errors.txt
echo "ended \$?" >> /work/result.txt
sync
echo o > /proc/sysrq-trigger
sleep 10
START

cat > "$out/work/session.sh" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS="$(dbus-daemon --session --fork --print-address)"
mkdir -p ~/.config ~/.local/share/applications ~/Descargas ~/shots
# The system asks for the shortcut in the name of an installed application.
sed 's|^Exec=.*|Exec=/work/tools-slint|' /work/tools-slint.desktop > ~/.local/share/applications/tools-slint.desktop
gsettings set org.gnome.shell enabled-extensions "['ubuntu-appindicators@ubuntu.com']"
gsettings set org.gnome.shell welcome-dialog-last-shown-version 999
gsettings set org.gnome.desktop.interface enable-animations false
gnome-shell --headless --wayland --wayland-display tools-test --virtual-monitor 1200x800 > /work/shell.txt 2>&1 &
for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/tools-test" ] && break; sleep 0.25; done
export WAYLAND_DISPLAY=tools-test
export DISPLAY=$(grep -o 'Using public X11 display :[0-9]*' /work/shell.txt | grep -o ':[0-9]*')
export XAUTHORITY=$(ls "$XDG_RUNTIME_DIR"/.mutter-Xwaylandauth.* | head -1)
dbus-update-activation-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE XAUTHORITY DBUS_SYSTEM_BUS_ADDRESS
sleep 4
python3 "/work/$1"
SESSION

(cd "$out/root" && find . -print0 | cpio -0 -o -H newc --quiet) | gzip -1 > "$out/start.img"
share() { echo "-virtfs local,path=$1,mount_tag=$2,security_model=none,multidevs=remap${3:-}"; }
timeout "${LIMIT:-240}" qemu-system-x86_64 -enable-kvm -cpu host -smp 6 -m 4096 -nic none -nographic -no-reboot -kernel "$kernel" -initrd "$out/start.img" \
  $(share /usr usr ,readonly=on) $(share /etc etc ,readonly=on) $(share "$out/work" work) \
  -append "console=ttyS0 quiet panic=-1 rdinit=/init" < /dev/null > "$out/console.txt" 2>&1 || echo "the machine did not end well: $out/console.txt"
cat "$out/work/result.txt"
grep -A30 Traceback "$out/work/errors.txt" || true
grep -q '^ended 0$' "$out/work/result.txt"
