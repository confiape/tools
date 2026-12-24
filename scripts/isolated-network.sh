#!/bin/bash
# Runs a test program in a small virtual machine without any network device, and in it
# makes a network with a router and other devices. So searching, waking and announcing
# never touch the real one, and nothing of this computer has to change. It needs
# qemu-system-x86_64, busybox, iproute2, util-linux and a kernel that can be read:
#   apt-get download linux-image-$(uname -r) && dpkg -x linux-image-*.deb kernel
#   KERNEL=kernel/boot/vmlinuz-$(uname -r) scripts/isolated-network.sh
set -euo pipefail
cd "$(dirname "$0")/.."
kernel=${KERNEL:-/boot/vmlinuz-$(uname -r)}
program=$(cargo test -p tools-core --test isolated_network --no-run --message-format=json 2>/dev/null | sed -n 's/.*"executable":"\([^"]*isolated_network[^"]*\)".*/\1/p')
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
mkdir -p "$root"/{bin,lib64,proc,sys,dev,tmp,modules}

add() {
  cp -L "$1" "$root/bin/"
  # Its libraries, where it looks for them.
  ldd "$1" 2>/dev/null | grep -o '/[^ ]*' | while read -r library; do mkdir -p "$root$(dirname "$library")"; cp -L "$library" "$root$library"; done || true
}
for tool in busybox ip nsenter unshare; do add "$(command -v $tool)"; done
strip -o "$root/bin/test-program" "$program"
ldd "$program" | grep -o '/[^ ]*' | while read -r library; do mkdir -p "$root$(dirname "$library")"; cp -L "$library" "$root$library"; done
for module in llc stp bridge veth; do
  file=$(modinfo -n $module)
  case "$file" in *.zst) zstd -qdc "$file" > "$root/modules/$module.ko" ;; *) cp "$file" "$root/modules/$module.ko" ;; esac
done

cat > "$root/init" <<'INIT'
#!/bin/busybox sh
for tool in $(/bin/busybox --list); do [ -e /bin/$tool ] || /bin/busybox ln -s busybox /bin/$tool; done
export PATH=/bin
# This shell prefers its own versions, which do less.
ip() { /bin/ip "$@"; }
nsenter() { /bin/nsenter "$@"; }
mount -t proc none /proc; mount -t sysfs none /sys; mount -t devtmpfs none /dev
for module in llc stp bridge veth; do insmod /modules/$module.ko; done
# Each device is a process with its own network.
device() { /bin/unshare --net sleep 100000 & device=$!; sleep 0.3; }
inside() { pid=$1; shift; nsenter --net=/proc/$pid/ns/net "$@"; }
ip link set lo up
ip link add bridge0 type bridge
ip address add 10.77.0.1/24 dev bridge0
ip link set bridge0 up
device; router=$device
device; quiet=$device
device; far=$device
at=0
for each in $router $quiet; do
  at=$((at + 1))
  ip link add port$at type veth peer name eth0 netns $each
  ip link set port$at master bridge0 up
  inside $each ip address add 10.77.0.$((at + 1))/24 dev eth0
  inside $each ip link set eth0 up
  inside $each ip link set lo up
done
ip route add default via 10.77.0.2
inside $router ip link add eth1 type veth peer name eth0 netns $far
inside $router ip address add 10.88.0.1/24 dev eth1
inside $router ip link set eth1 up
inside $router sysctl -qw net.ipv4.ip_forward=1
inside $router ip route add unreachable 10.99.0.0/24
inside $far ip address add 10.88.0.2/24 dev eth0
inside $far ip link set eth0 up
inside $far ip route add default via 10.88.0.1
# It ignores the ping.
inside $quiet sysctl -qw net.ipv4.icmp_echo_ignore_all=1
# For the sockets of ping, as Ubuntu and Android have it.
sysctl -qw net.ipv4.ping_group_range="0 2147483647"
sleep 2
RUST_BACKTRACE=1 /bin/test-program --ignored --test-threads 1 --nocapture && echo ISOLATED-NETWORK-OK
poweroff -f
INIT
chmod +x "$root/init"
(cd "$root" && find . -print0 | cpio -0 -o -H newc --quiet) | gzip -1 > "$root.img"
trap 'rm -rf "$root" "$root.img" "$root.log"' EXIT
timeout 90 qemu-system-x86_64 -enable-kvm -cpu host -m 1024 -nic none -nographic -no-reboot -kernel "$kernel" -initrd "$root.img" -append "console=ttyS0 quiet panic=-1 rdinit=/init" < /dev/null | tee "$root.log"
grep -q ISOLATED-NETWORK-OK "$root.log"
