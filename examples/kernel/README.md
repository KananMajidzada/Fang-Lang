# Fang kernel

A small x86-64 guest for QEMU. Fang implements the serial console, command parser, and shell. A Multiboot entry in assembly sets up the CPU and provides port I/O through the C ABI. [Multiboot reference](https://www.dcs.ed.ac.uk/home/iainr/documentation/grub/multiboot.html)

From the repository root, build the compiler and open the guest in a separate QEMU window.

```sh
cargo build --offline --locked --release
sh examples/kernel/kernel.sh window
```

Select the serial console tab if needed. At the `fang>` prompt, type `help`, `version`, `echo TEXT`, `clear`, or `halt`. `version` displays the kernel name, architecture, and Kanan Majidzada. The shell accepts printable ASCII, backspace, and CR, LF, or CRLF line endings. `halt` exits QEMU.

Use `sh examples/kernel/kernel.sh serial` for an interactive terminal session, or `sh examples/kernel/kernel.sh test` for the headless boot and shell test. The script uses Clang, LLD, `llvm-objcopy`, and QEMU system emulation. The headless test also uses Python 3. The window requires a QEMU build with GTK and access to the desktop session. You can select a different QEMU executable with `FANG_QEMU_SYSTEM`. [QEMU display options](https://www.qemu.org/docs/master/system/invocation.html#display-options)
