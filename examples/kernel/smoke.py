"""Boot the actual QEMU guest and exercise its serial shell."""

import os
import selectors
import subprocess
import sys
import time


def smoke(command):
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as guest:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(guest.stdout, selectors.EVENT_READ)
                pending = bytearray()

                def expect(marker, *, at_start=True):
                    deadline = time.monotonic() + 8
                    while marker not in pending:
                        remaining = deadline - time.monotonic()
                        if remaining <= 0 or not selector.select(remaining):
                            raise AssertionError(f"timed out waiting for {marker!r}: {pending!r}")
                        chunk = os.read(guest.stdout.fileno(), 4096)
                        if not chunk:
                            raise AssertionError(f"guest exited before {marker!r}: {pending!r}")
                        pending.extend(chunk)
                    start = pending.index(marker)
                    if at_start and start != 0:
                        raise AssertionError(f"unexpected shell output: {pending[:start]!r}")
                    end = start + len(marker)
                    del pending[:end]

                def send(line):
                    guest.stdin.write(line)
                    guest.stdin.flush()

                expect(b"Fang kernel\r\nType help for commands.\r\n\r\nfang> ", at_start=False)
                send(b"help\r")
                expect(b"help\r\nhelp  version  echo TEXT  clear  halt\r\nfang> ")
                send(b"version\r\n")
                expect(b"version\r\nFang kernel\r\nx86-64\r\nKanan Majidzada\r\nfang> ")
                send(b"echo FaX\x08ng\n")
                expect(b"echo FaX\x08 \x08ng\r\nFang\r\nfang> ")
                send(b"echo\r")
                expect(b"echo\r\n\r\nfang> ")
                send(b"versionx\r")
                expect(b"versionx\r\nUnknown command. Try help.\r\nfang> ")
                send(b"clear\r")
                expect(b"clear\r\n\x1b[2J\x1b[Hfang> ")
                send(b"halt\r")
                expect(b"halt\r\nHalting.\r\n")
                status = guest.wait(timeout=5)
                assert status == 33, f"QEMU debug-exit status: {status}"
        finally:
            if guest.poll() is None:
                guest.kill()
    print("Fang kernel boot, shell commands, editing, and halt passed")


if __name__ == "__main__":
    smoke(sys.argv[1:])
