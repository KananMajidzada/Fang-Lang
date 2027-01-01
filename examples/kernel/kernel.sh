#!/bin/sh
set -eu

example=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$example/../.." && pwd)
output="$root/target/fang-kernel"
fang=${FANG:-"$root/target/release/fang"}
if [ -x /usr/bin/qemu-system-x86_64 ]; then
    qemu=${FANG_QEMU_SYSTEM:-/usr/bin/qemu-system-x86_64}
else
    qemu=${FANG_QEMU_SYSTEM:-qemu-system-x86_64}
fi

mode=${1:-window}
case "$mode" in
    build|test|serial|window) ;;
    *) echo 'Usage: sh examples/kernel/kernel.sh [build|test|serial|window]' >&2; exit 2 ;;
esac

mkdir -p "$output"
scratch=$(mktemp -d "$output/.build.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
"${FANG_CLANG:-clang}" -c "$example/boot.s" -o "$scratch/boot.o"
"$fang" build --freestanding "$example/kernel.fang" --entry _boot \
    --linker-script "$example/kernel.ld" --link-object "$scratch/boot.o" -o "$scratch/kernel.elf"
"${FANG_OBJCOPY:-llvm-objcopy}" -O binary "$scratch/kernel.elf" "$scratch/kernel.bin"
mv -- "$scratch/kernel.elf" "$scratch/kernel.bin" "$output/"
rm -- "$scratch/boot.o"
rmdir -- "$scratch"
trap - EXIT

set -- -machine pc,accel=tcg -m 32M -nodefaults -vga none -nic none \
    -monitor none -no-reboot -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -kernel "$output/kernel.bin"
case "$mode" in
    build) printf '%s\n' "$output/kernel.bin" ;;
    test) exec python3 "$example/smoke.py" "$qemu" "$@" -display none -serial stdio ;;
    serial) exec "$qemu" "$@" -display none -serial stdio ;;
    window) exec "$qemu" "$@" -name 'Fang kernel' -display gtk,show-tabs=on -serial vc ;;
esac
