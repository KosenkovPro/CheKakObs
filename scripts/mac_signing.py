"""Local signing by default. Only an explicit profile enables upload to Apple."""
import json
from pathlib import Path
import plistlib
import re
import subprocess
import tempfile

from release_set import BINS


def team_id(identity):
    match = re.fullmatch(r"Developer ID Application: .+ \(([A-Z0-9]{10})\)", identity)
    if not match:
        raise ValueError("Supply the full Developer ID Application identity including (TEAMID)")
    return match[1]


def verify(app, mode, team=None):
    if mode not in ("adhoc", "developer-id", "notarized"):
        raise ValueError("Unknown macOS signature mode")
    if mode != "adhoc" and not re.fullmatch(r"[A-Z0-9]{10}", team or ""):
        raise ValueError("Missing or invalid Developer ID team")
    bindir = app / "Contents/MacOS"
    for item in [*(bindir / name for name in BINS), app]:
        subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "--verbose=2", item],
                       check=True)
        details = subprocess.run(["/usr/bin/codesign", "-dv", "--verbose=4", item],
                                 check=True, capture_output=True, text=True).stderr
        if mode == "adhoc":
            if "Signature=adhoc" not in details.splitlines():
                raise ValueError(f"Expected local signature on {item}")
            continue
        lines = details.splitlines()
        if (f"TeamIdentifier={team}" not in lines
                or not any(line.startswith("Authority=Developer ID Application: ") for line in lines)
                or not any(line.startswith("Timestamp=") for line in lines)
                or not re.search(r"flags=0x[0-9a-fA-F]+\([^)]*\bruntime\b", details)):
            raise ValueError(f"Unexpected signing team, authority, timestamp or runtime on {item}")
    if mode == "notarized":
        subprocess.run(["/usr/bin/xcrun", "stapler", "validate", app], check=True)
        subprocess.run(["/usr/sbin/spctl", "--assess", "--type", "execute", "--verbose=2", app],
                       check=True)


def sign(app, identity, profile):
    if profile and not identity:
        raise ValueError("Notarization requires Developer ID")
    team = team_id(identity) if identity else None
    flags = ["/usr/bin/codesign", "--force", "--sign", identity or "-"]
    if identity:
        flags.extend(["--timestamp", "--options", "runtime"])
    for name in BINS[1:]:
        subprocess.run([*flags, app / "Contents/MacOS" / name], check=True)
    with tempfile.TemporaryDirectory(dir=app.parent.parent) as temp:
        if identity:
            entitlements = Path(temp) / "desktop.entitlements"
            entitlements.write_bytes(plistlib.dumps({"com.apple.security.device.audio-input": True}))
            flags.extend(["--entitlements", entitlements])
        subprocess.run([*flags, app], check=True)
        mode = "developer-id" if identity else "adhoc"
        verify(app, mode, team)
        if profile:
            package = Path(temp) / "CheKakObs.zip"
            subprocess.run(["/usr/bin/ditto", "-c", "-k", "--keepParent", app, package], check=True)
            result = subprocess.run(["/usr/bin/xcrun", "notarytool", "submit", package,
                                     "--keychain-profile", profile, "--wait", "--output-format", "json"],
                                    check=True, stdout=subprocess.PIPE)
            receipt = json.loads(result.stdout)
            print("Apple submission:", receipt.get("id"), receipt.get("status"), flush=True)
            if receipt.get("status") != "Accepted":
                raise ValueError("Apple did not accept the signed application")
            subprocess.run(["/usr/bin/xcrun", "stapler", "staple", app], check=True)
            mode = "notarized"
            verify(app, mode, team)
    return {"mode": mode, "team": team}
