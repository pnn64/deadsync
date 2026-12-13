"""Linux test fixture for libxcb clients on a private abstract X11 socket.

Provide the DPMS extension missing from Xvfb. Check wire requests, restore
order, failure handling and log messages against the pinned crate.
"""
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys

BIN = Path(os.environ.get("CARGO_TARGET_DIR", "target/idle-reference/target")) / "release/idle-reference"
DPMS, SAVER = 159, 147
BOTH = {b"DPMS": DPMS, b"MIT-SCREEN-SAVER": SAVER}


def read(stream, n):
    data = stream.read(n)
    if len(data) != n:
        raise EOFError(f"short X11 message ({len(data)} of {n})")
    return data


def session(client, extensions, enabled, errors):
    requests = []
    with client.makefile("rb") as stream:
        order, _, _, name, auth = struct.unpack("=cxHHHHxx", read(stream, 12))
        if order != b"l":
            raise ValueError("fixture requires a little-endian host")
        read(stream, ((name+3) & ~3) + ((auth+3) & ~3))
        # One screen, no pixmap formats or depths. No graphics requests needed.
        setup = struct.pack("<IIIIHHBBBBBBBB4x", 1, 0x200000, 0x1fffff, 0, 0, 65535,
                            1, 0, 0, 0, 32, 32, 8, 255) + bytes(40)
        client.sendall(struct.pack("<BxHHH", 1, 11, 0, len(setup)//4) + setup)
        pending = b""
        seq = 0
        while header := stream.read(4):
            seq += 1
            major, minor, words = struct.unpack("<BBH", header)
            payload = read(stream, words*4-4)
            reply = bytearray(32)
            struct.pack_into("<BxH", reply, 0, 1, seq)
            if major == 98:  # QueryExtension
                length, = struct.unpack_from("<H", payload)
                key = payload[4:4+length]
                requests.append(key.decode())
                if key in extensions:
                    reply[8:10] = bytes([1, extensions[key]])
            elif major == 43:  # GetInputFocus, XCB's checked request fence
                requests.append("fence")
            else:
                if major == DPMS and minor in (4, 5, 7) and not payload:
                    action = {4: "enable", 5: "disable", 7: "info"}[minor]
                    if action == "disable" and "disable" in requests:
                        action = "restore-disabled"
                    reply[10] = int(enabled)
                elif major == SAVER and minor == 5:
                    value, = struct.unpack("<I", payload)
                    action = {0: "resume", 1: "suspend"}[value]
                else:
                    raise ValueError((major, minor, payload))
                requests.append(action)
                if action in errors:
                    struct.pack_into("<BBHIHB", reply, 0, 0, errors[action], seq, 42, minor, major)
                    if action != "info":
                        # Return the error together with the check fence. Otherwise
                        # the client can close before the final fence is delivered.
                        pending = reply
                        continue
                elif action != "info":
                    continue
            client.sendall(pending + reply)
            pending = b""
    return requests


def fixture(listener, env, side, extensions, enabled, errors):
    with subprocess.Popen([BIN, side], env=env, stdout=subprocess.PIPE, text=True) as proc:
        client, _ = listener.accept()
        with client:
            client.settimeout(4)
            trace = session(client, extensions, enabled, errors)
        output, _ = proc.communicate(timeout=4)
        if proc.returncode:
            raise RuntimeError(f"{side}: {proc.returncode}")
    return trace, output


def benchmark(listener, env, case, pairs):
    # The client is pinned independently of this server process.
    extensions = BOTH if case == "both" else {b"DPMS": DPMS}
    with subprocess.Popen(["taskset", "-c", "6", BIN, str(pairs), case], env=env) as proc:
        count = 2 + 2 * (32 * (pairs + 1) if pairs else 3 + 32)
        for _ in range(count):
            client, _ = listener.accept()
            with client:
                client.settimeout(4)
                session(client, extensions, True, {})
        if proc.wait(timeout=5):
            raise RuntimeError(f"benchmark failed: {proc.returncode}")


def main():
    number = 10000 + os.getpid() % 40000
    env = dict(os.environ, DISPLAY=f":{number}", XAUTHORITY="/dev/null")
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(f"\0/tmp/.X11-unix/X{number}")
        listener.listen()
        listener.settimeout(5)
        if len(sys.argv) > 1:
            return benchmark(listener, env, sys.argv[1], int(sys.argv[2]))
        cases = [({}, False, {})]
        for errors in ({}, {"suspend": 1}, {"resume": 10}):
            cases.append(({b"MIT-SCREEN-SAVER": SAVER}, False, errors))
        for enabled in (False, True):
            for extensions in ({b"DPMS": DPMS}, BOTH):
                cases.append((extensions, enabled, {}))
                failures = ["info", "disable", "enable" if enabled else "restore-disabled"]
                if extensions == BOTH:
                    failures += ["resume", "suspend"]
                for error in failures:
                    cases.append((extensions, enabled, {error: 10}))
        cases += [(BOTH, True, {"disable": 8, "suspend": 2}),
                  (BOTH, True, {"info": 2, "suspend": 1}),
                  (BOTH, True, {"enable": 10, "resume": 1})]
        cases += [(BOTH, True, {"suspend": code}) for code in [*range(1, 18), 128]]
        for case in cases:
            old, new = (fixture(listener, env, side, *case) for side in ("old", "new"))
            if os.environ.get("TRACE"):
                print(case, old)
            if old != new:
                raise AssertionError((case, old, new))
        print(f"{len(cases)} matching protocol traces and diagnostics")
    for display in (None, "", "bad-display"):
        env = os.environ.copy()
        if display is None:
            env.pop("DISPLAY", None)
        else:
            env["DISPLAY"] = display
        old, new = (subprocess.check_output([BIN, side], env=env, timeout=4)
                    for side in ("old", "new"))
        if old != new:
            raise AssertionError((display, old, new))
    print("Matching unset, empty and invalid DISPLAY diagnostics")


if __name__ == "__main__":
    main()
