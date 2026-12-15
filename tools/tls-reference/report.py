"""Summarize TLS comparisons from raw paired thread-cycle and heap counters."""
from collections import defaultdict
import csv
from statistics import median


def summarize(directory, pairs, *, component=None):
    timings = defaultdict(list)
    with (directory / "cycles.csv").open(newline="") as src:
        for label, index, n, old, new, old_ns, new_ns in csv.reader(src):
            if int(index) != len(timings[label]):
                raise ValueError(f"{label} pair missing or out of sequence")
            timings[label].append(tuple(int(x) / int(n) for x in (old, new, old_ns, new_ns)))
    heap = {}
    with (directory / "allocations.csv").open(newline="") as src:
        for label, side, n, calls, size, reallocs, growth, live, peak in csv.reader(src):
            heap[label, side] = (int(n), *(int(x) / int(n) for x in (calls, size, reallocs, growth)),
                                 int(live), int(peak))
    if component == "alerts":
        expected = {"fatal", "warning_then_fatal", "warning_limit", "malformed"}
    elif component == "configuration":
        expected = {"private_roots", "extended_roots", "tls12_full", "tls12_resumed",
                    "tls13_full", "tls13_resumed"}
        expected.update(f"tls{version}_only_{cipher}_{kind}" for version in (12, 13)
                        for cipher in ("aes128", "aes256", "chacha") for kind in ("full", "resumed"))
        expected.update(f"tls{version}_clock_{kind}" for version in (12, 13)
                        for kind in ("full", "resumed"))
        expected.update(f"root_{op}_{case}" for op in ("add", "replace")
                        for case in ("short", "version", "algorithm", "duplicate"))
    elif component == "paused":
        expected = {"initial_alert", "initial_failed_read", "initial_failed_write", "initial_failed_flush",
                    "open_drop", "open_send", "tls12_paused", "tls13_paused", "tls12_send", "tls13_send", "tls13_retry_send",
                    "tls13_protected_read", "tls13_finished_send", "tls13_blocked_send",
                    "tls12_flight_read", "tls12_flight_send", "tls12_renew_flight_read",
                    "tls12_renew_flight_send", "tls12_first_write", "tls12_first_read",
                    "tls13_first_write", "tls13_first_read"}
        expected.update(f"{label}_queued_{part}" for label in ("tls12", "tls12_renew", "tls13")
                        for part in ("flight", "application"))
        expected.update(f"{label}_flight_{stall}" for label in ("tls12", "tls12_renew", "tls13")
                        for stall in ("zero", "stall"))
        expected.update(f"{label}_hello_zero_{count}"
                        for label in ("tls12", "tls13", "tls13_retry") for count in (1, 3))
    elif component == "applications":
        expected = {f"tls{version}_{work}" for version in (12, 13) for work in ("https", "wss")}
    elif component == "mlkem":
        expected = {f"{group}_{work}" for group in ("mlkem768", "hybrid")
                    for work in ("start", "agree", "roundtrip", "tls13_handshake")}
    elif component in ("x25519", "p256", "p384"):
        expected = {f"{component}_{work}" for work in
                    ("start", "agree", "full", "tls12_handshake", "tls13_handshake")}
    elif component == "trust":
        expected = {"direct_rsa", "direct_ec", "constrained", "alternate", "wrong_name",
                    "expired", "unknown", "bad_signature", "excluded"}
    elif component == "mldsa":
        expected = {f"mldsa{n}_{work}" for n in (44, 65, 87) for work in ("chain", "tls13", "bad")}
    elif component in ("ed25519", "p521"):
        expected = {f"{component}_{work}" for work in ("tls12", "tls13", "bad", "chain")}
    elif component == "rsa":
        expected = {f"rsa2048_{mode}_{digest}" for mode in ("pkcs1", "pss")
                    for digest in (256, 384, 512)} | {"rsa3072_pss_256", "rsa4096_pss_256"}
    elif component == "x509":
        expected = {f"{curve}_{work}" for curve in ("p256", "p384")
                    for work in ("parse", "verify")} | {"rsa_parse"}
    elif component == "tls12":
        expected = {f"{auth}_{suite}_{mode}" for auth in ("rsa", "ecdsa")
                    for suite in ("aes128", "aes256", "chacha20") for mode in ("full", "resumed")}
    elif component == "handshake":
        expected = {f"{suite}_{mode}" for suite in ("aes128", "aes256", "chacha20")
                    for mode in ("full", "resumed")}
    elif component == "hello":
        expected = {"client_default", "client_resumed", "client_retry", "server_hybrid",
                    "server_retry", "server_tls12", "server_x25519", "encrypted_extensions"}
    elif component == "schedule":
        expected = {f"sha{bits}_{work}" for bits in (256, 384)
                    for work in ("transcript", "full", "resumed", "binder", "update")}
    elif component == "kdf":
        expected = {f"sha{bits}_{work}" for bits in (256, 384)
                    for work in ("hash_64", "hash_4096", "hmac", "hkdf", "prf")}
    else:
        workloads = ([f"{cipher}_{size}" for cipher in ("aes128", "aes256", "chacha20")
                      for size in (64, 16384)]
                     if component == "records" else ("full", "resumed", "64", "16384"))
        expected = {f"tls{version}_{work}" for version in (12, 13) for work in workloads}
    if component == "auth":
        expected.update(f"tls{version}_request_{work}" for version in (12, 13) for work in (1, 128, "reject"))
    if component == "renewal":
        expected.update(("renew_aes128", "renew_aes256", "renew_chacha", "renew_empty"))
    if component == "hints":
        expected.update(("hint_x25519", "hint_p256", "hint_hybrid", "hint_p384"))
    if component == "rejections":
        expected.update(("tls12_bad_tag", "tls13_bad_tag"))
    if component == "updates":
        expected.update(("update_1_64", "update_1_16384", "update_4_64"))
    fills = set() if component not in (None, "configuration", "updates", "rejections", "hints", "renewal", "auth") else {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "writes":
        expected.update(f"tls{version}_{size}" for version in (12, 13)
                        for size in (16385, 65536, 65537))
        expected.update(f"tls{version}_retry_write_{size}" for version in (12, 13)
                        for size in (64, 32769))
        expected.update(f"tls{version}_empty_{case}" for version in (12, 13)
                        for case in ("read", "write", "buffered_read", "buffered_write"))
        expected.update(f"tls{version}_read_{case}" for version in (12, 13)
                        for case in ("retry", "reset", "eof"))
        expected.update(f"tls{version}_duplex_{case}" for version in (12, 13)
                        for case in ("read", "write", "flush", "zero_read", "zero_write", "zero_flush"))
        expected.update(f"tls{version}_coalesced_{case}" for version in (12, 13)
                        for case in ("2", "8", "32", "short"))
        expected.add("tls13_coalesced_update")
        expected.update(f"tls{version}_failed_{case}" for version in (12, 13)
                        for case in ("read", "write", "flush"))
        expected.update(f"tls{version}_response_{case}" for version in (12, 13)
                        for case in ("full", "pair", "mixed"))
        expected.add("update_1_65536")
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "configuration":
        fills.update(f"{label}_fill" for label in expected if label.endswith("_resumed"))
    if component == "bounds":
        expected.update(f"bounds_{case}" for case in (
            "header", "split", "coalesced", "maximum", "overflow", "fragmented"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "misplaced":
        expected.update(f"misplaced_{case}" for case in (
            "complete", "names", "alpn", "share", "binder", "order"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "ordering":
        expected.update(("ordering_initial", "ordering_retry", "tls12_ordering_done",
                         "tls12_ordering_finished", "tls13_ordering_certificate", "tls13_ordering_proof"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "post":
        expected.update(f"tls{version}_post_{case}" for version in (12, 13)
                        for case in ("finished", "short", "split"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "ccs":
        expected.update(f"tls12_ccs_{case}" for case in (
            "long", "application", "wrong_ticket", "bad_ticket", "split_finished", "renew_partial"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "resumption":
        expected.update(f"tls12_resumption_{case}" for case in (
            "suite", "ems", "lifetime", "length", "truncated", "trailing"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "encrypted":
        expected.update(f"tls13_encrypted_{case}" for case in (
            "sni_data", "unoffered", "version", "key_short", "ech_suites", "late_duplicate"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "negotiation":
        expected.update(f"hello_{case}" for case in (
            "downgrade", "echo", "point_format", "suite12", "sni", "many_duplicate"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "selection":
        expected.update(f"tls13_psk_{case}" for case in (
            "unsolicited", "short", "duplicate", "index", "hash"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "retry":
        expected.update(f"tls13_retry_{case}" for case in (
            "cookie", "large", "x25519", "p256", "p384", "hybrid", "empty", "suite"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "keyshare":
        expected.update(f"tls13_{case}" for case in (
            "missing_share", "short_share", "bad_p384", "bad_hybrid"))
        expected.update(f"tls12_{case}" for case in (
            "x25519", "p256", "p384", "bad_x25519", "bad_p256", "bad_p384", "unoffered", "done"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "requests":
        expected.update(f"tls{version}_{case}" for version in (12, 13)
                        for case in ("names128", "late_name", "empty_list", "request_error"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "certwire":
        expected.update(f"tls{version}_{case}" for version in (12, 13)
                        for case in ("stapled", "cert_limit", "cert_short", "status_short"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "finished":
        expected.update(f"tls{version}_{case}" for version in (12, 13)
                        for case in ("finish128", "finish256", "finish_chacha", "finish_short"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "schemes":
        expected.update(f"tls{version}_{case}" for version in (12, 13)
                        for case in ("unknown_scheme", "legacy_scheme", "wrong_key", "truncated"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "proofs":
        expected.update(f"tls{version}_{case}" for version in (12, 13)
                        for case in ("changed", "short", "broken", "reversed"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "policy":
        expected.update(f"tls{version}_{case}" for version in (12, 13)
                        for case in ("permitted", "alternate", "other", "outside"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "certificates":
        expected.update(f"tls{version}_{case}" for version in (12, 13)
                        for case in ("chain", "unknown", "name", "expired"))
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"}
    if component == "alpn":
        expected.update(f"tls{version}_alpn_{count}_{kind}" for version in (12, 13)
                        for count in (2, 128) for kind in ("full", "resumed"))
        fills = {f"{label}_fill" for label in expected if label.endswith("_resumed")}
    if component == "hosts":
        hosts = {f"tls{version}_hosts_{n}" for version in (12, 13) for n in (32, 33)}
        expected.update(hosts)
        fills = {"tls12_resumed_fill", "tls13_resumed_fill"} | {f"{label}_fill" for label in hosts}
    if component == "tickets":
        expected.update(("ticket_single", "ticket_burst", "ticket_stateless"))
        fills = {f"{label}_fill" for label in expected if label.endswith("_resumed") or label.startswith("ticket_")}
    if set(timings) != expected or set(heap) != {
            (label, side) for label in expected | fills for side in ("old", "new")}:
        raise ValueError("incomplete TLS measurement set")
    lines = ["| Workload | Reference cycles | Second cycles | Paired change | Reference us | Second us |",
             "| --- | ---: | ---: | ---: | ---: | ---: |"]
    for label, rows in timings.items():
        if len(rows) != pairs:
            raise ValueError(f"{label} expected {pairs} pairs, found {len(rows)}")
        a, b, x, y = map(median, zip(*rows))
        ratio = median(new / old for old, new, _, _ in rows)
        lines.append(f"| {label} | {a:,.0f} | {b:,.0f} | {ratio-1:+.2%} | {x/1000:,.2f} | {y/1000:,.2f} |")
    lines += ["", "| Workload | Side | N | Allocations/op | Bytes/op | Reallocations/op | Growth B/op | Live delta B | Peak B |",
              "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for (label, side), (n, calls, size, reallocs, growth, live, peak) in heap.items():
        lines.append(f"| {label} | {side} | {n} | {calls:.2f} | {size:,.2f} | {reallocs:.2f} | "
                     f"{growth:,.2f} | {live:,} | {peak:,} |")
    return "\n".join(lines) + "\n"
