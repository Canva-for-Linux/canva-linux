#!/usr/bin/python3 -I
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests launcher/canva-launcher.c, built with the address and undefined behaviour sanitizers. The compositor, the bus
and the manager are stand-ins."""
import os
import pathlib
import socket
import struct
import subprocess
import tempfile
import threading
import time
import unittest

SOURCE = pathlib.Path(__file__).resolve().parent.parent / "launcher/canva-launcher.c"


def message(obj, op, body=b""):
    return struct.pack("<II", obj, (len(body) + 8) << 16 | op) + body


def announce(name, interface):
    text = interface.encode() + b"\0"
    return message(2, 0, struct.pack("<II", name, len(text)) + text.ljust((len(text) + 3) & ~3, b"\0") + struct.pack("<I", 1))


def receive(s, length):
    data = b""
    while len(data) < length:
        part = s.recv(length - len(data))
        if not part:
            break
        data += part
    return data


class Launcher(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.build = tempfile.TemporaryDirectory()
        d = pathlib.Path(cls.build.name)
        manager = d / "manager"
        manager.write_text('#!/bin/sh\nprintf "%s\\n" "$CANVA_LINUX_LAUNCHER" "$WAYLAND_DISPLAY" "$@"\n')
        manager.chmod(0o755)
        cls.manager, cls.program = manager, d / "launcher"
        subprocess.run([os.environ.get("CC", "cc"), "-std=gnu17", "-g", "-O1", "-Wall", "-Wextra", "-Werror",
                        "-fsanitize=address,undefined", "-fno-sanitize-recover=all", f'-DMANAGER="{manager}"',
                        "-o", cls.program, SOURCE], check=True)

    @classmethod
    def tearDownClass(cls):
        cls.build.cleanup()

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        d = self.run = pathlib.Path(self.dir.name)
        self.env = {"XDG_RUNTIME_DIR": str(d), "WAYLAND_DISPLAY": "wayland-9", "HOME": str(d), "PATH": "/usr/bin:/bin",
                    "DBUS_SESSION_BUS_ADDRESS": f"unix:path={d}/bus"}
        self.servers = {}
        for name in ("wayland-9", "bus"):
            s = socket.socket(socket.AF_UNIX)
            s.bind(str(d / name))
            s.listen(64)
            s.settimeout(5)
            self.servers[name] = s
        self.proxy = subprocess.Popen([self.program, "--proxy"], env=self.env, stderr=subprocess.PIPE)
        for _ in range(250):
            if (d / "wayland-canva").exists() and (d / "bus-canva").exists():
                break
            time.sleep(0.02)

    def tearDown(self):
        self.assertIsNone(self.proxy.poll(), "the proxy ended")
        self.proxy.terminate()
        errors = self.proxy.communicate()[1]
        self.assertNotIn(b"Sanitizer", errors)
        self.assertNotIn(b"runtime error", errors)
        for s in self.servers.values():
            s.close()
        self.dir.cleanup()

    def pair(self, proxied, real):
        for _ in range(100):  # the socket exists a moment before it is listened on
            client = socket.socket(socket.AF_UNIX)
            client.settimeout(5)
            try:
                client.connect(str(self.run / proxied))
                break
            except ConnectionRefusedError:
                client.close()
                time.sleep(0.02)
        server = self.servers[real].accept()[0]
        server.settimeout(5)
        self.addCleanup(client.close)
        self.addCleanup(server.close)
        return client, server

    def wayland(self):
        client, server = self.pair("wayland-canva", "wayland-9")
        hello = message(1, 1, struct.pack("<I", 2))
        client.sendall(hello)
        self.assertEqual(receive(server, len(hello)), hello)
        return client, server

    def test_only_the_two_globals_are_hidden(self):
        client, server = self.wayland()
        keep = [announce(1, "wl_compositor"), announce(3, "zwp_linux_dmabuf_v1x"), announce(5, "xdg_wm_base")]
        server.sendall(keep[0] + announce(2, "zwp_linux_dmabuf_v1") + keep[1]
                       + announce(4, "zwp_keyboard_shortcuts_inhibit_manager_v1") + keep[2])
        want = b"".join(keep)
        self.assertEqual(receive(client, len(want)), want)

    def test_messages_cut_anywhere_arrive_whole(self):
        client, server = self.wayland()
        data = announce(1, "wl_shm") + announce(2, "zwp_linux_dmabuf_v1") + announce(3, "wl_seat")
        for i in range(len(data)):
            server.sendall(data[i:i + 1])
        want = announce(1, "wl_shm") + announce(3, "wl_seat")
        self.assertEqual(receive(client, len(want)), want)

    def test_file_descriptors_pass(self):
        client, server = self.wayland()
        read, write = os.pipe()
        data = message(7, 0)
        socket.send_fds(client, [data], [write])
        os.close(write)
        got, fds, _, _ = socket.recv_fds(server, 100, 4)
        self.assertEqual((got, len(fds)), (data, 1))
        os.write(fds[0], b"clipboard")
        os.close(fds[0])
        self.assertEqual(os.read(read, 100), b"clipboard")
        self.assertEqual(os.read(read, 100), b"")  # the proxy kept no copy
        os.close(read)

    def test_a_slow_reader_loses_nothing_and_holds_up_nobody(self):
        client, server = self.wayland()
        data = b"".join(message(9, i % 100, struct.pack("<I", i) * 200) for i in range(4000))
        sender = threading.Thread(target=client.sendall, args=(data,))
        client.settimeout(30)
        sender.start()
        other, other_server = self.wayland()
        other_server.sendall(announce(1, "wl_seat"))
        self.assertEqual(receive(other, 8), announce(1, "wl_seat")[:8])
        self.assertEqual(receive(server, len(data)), data)
        sender.join()

    def test_a_malformed_message_ends_only_its_connection(self):
        good, good_server = self.wayland()
        bad, _ = self.wayland()
        bad.sendall(struct.pack("<II", 1, 4 << 16))
        self.assertEqual(bad.recv(10), b"")
        good.sendall(message(1, 0, b"abcd"))
        self.assertEqual(receive(good_server, 12), message(1, 0, b"abcd"))

    def test_the_bus_sees_the_real_user(self):
        client, server = self.pair("bus-canva", "bus")
        client.sendall(b"\0AUTH EXTERNAL 30\r\n")
        want = b"\0AUTH EXTERNAL " + str(os.getuid()).encode().hex().encode() + b"\r\n"
        self.assertEqual(receive(server, len(want)), want)
        rest = b"NEGOTIATE_UNIX_FD\r\nBEGIN\r\nAUTH EXTERNAL 30\r\n"  # after BEGIN nothing is changed
        client.sendall(rest)
        self.assertEqual(receive(server, len(rest)), rest)

    def test_the_sockets_are_private(self):
        for name in ("wayland-canva", "bus-canva"):
            self.assertEqual((self.run / name).stat().st_mode & 0o077, 0)

    def test_the_manager_is_started_behind_the_proxy(self):
        out = subprocess.run([self.program, "run", "canva://x?a=$(id)"], env=self.env, capture_output=True, text=True, timeout=20)
        self.assertEqual(out.stdout.splitlines(), [str(self.program), "wayland-canva", "run", "canva://x?a=$(id)"], out.stderr)

    @unittest.skipIf(os.getuid() == 0, "not done for root")
    def test_menu_entries_of_earlier_versions_are_corrected(self):
        entry = self.run / ".local/share/applications/io.github.canva_for_linux.Canva.desktop"
        entry.parent.mkdir(parents=True)
        for program in ('"canva-linux"', f'"{self.manager}"'):
            entry.write_text(f"[Desktop Entry]\nExec={program} run %U\nIcon=x\n")
            subprocess.run([self.program, "diagnose"], env=self.env, check=True, capture_output=True, timeout=20)
            self.assertEqual(entry.read_text(), "[Desktop Entry]\nExec=canva-linux run %U\nIcon=x\n")


if __name__ == "__main__":
    unittest.main()
