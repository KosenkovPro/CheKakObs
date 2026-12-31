"""Sign staged Windows executables using the current user's certificate store."""
import os
from pathlib import Path
import re
import subprocess
from urllib.parse import urlsplit

from release_set import BINS


def signing_options(thumbprint, timestamp):
    if not re.fullmatch(r"[a-fA-F0-9]{40}", thumbprint or ""):
        raise ValueError("Supply the 40 hex digits of the signing certificate thumbprint")
    endpoint = urlsplit(timestamp or "")
    if (endpoint.scheme != "https" or not endpoint.hostname or endpoint.username is not None
            or endpoint.fragment or any(c.isspace() for c in timestamp)):
        raise ValueError("Supply an HTTPS RFC 3161 timestamp URL without credentials or fragment")
    sdk = Path(os.environ["ProgramFiles(x86)"]) / "Windows Kits/10/bin"
    tools = [path for path in sdk.glob("*/x64/signtool.exe")
             if path.is_file() and re.fullmatch(r"\d+(\.\d+){3}", path.parents[1].name)]
    if not tools:
        raise ValueError("Install the Windows SDK x64 signing tools")
    tool = max(tools, key=lambda path: tuple(map(int, path.parents[1].name.split("."))))
    return tool, thumbprint.upper(), timestamp


def verify(root, thumbprint):
    # Keep paths out of the PowerShell source, including paths with [ ] or quotes.
    powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    command = r"""
$ErrorActionPreference = 'Stop'
$signature = Get-AuthenticodeSignature -LiteralPath $env:CK_SIGNED_EXE
if (!$env:CK_SIGNER) {
    if ($signature.Status -ne 'NotSigned') { throw 'Expected an unsigned candidate' }
} elseif ($signature.Status -ne 'Valid' -or $signature.SignatureType -ne 'Authenticode' -or
          $signature.SignerCertificate.Thumbprint -ne $env:CK_SIGNER -or
          $null -eq $signature.TimeStamperCertificate) {
    throw "Invalid publisher, signature or timestamp on $env:CK_SIGNED_EXE ($($signature.Status))"
}
"""
    for binary in BINS:
        env = dict(os.environ, CK_SIGNED_EXE=str(root / (binary + ".exe")), CK_SIGNER=thumbprint or "")
        # Windows PowerShell 5.1 cannot load the Security module inherited
        # from a PowerShell 7 host. Resolve only the inbox module for this child.
        env["PSModulePath"] = str(powershell.parent / "Modules")
        subprocess.run([powershell, "-NoProfile", "-NonInteractive", "-Command", command],
                       env=env, check=True, timeout=120)


def sign(root, options):
    tool, thumbprint, timestamp = options
    for binary in BINS:
        path = root / (binary + ".exe")
        subprocess.run([tool, "sign", "/s", "My", "/sha1", thumbprint, "/fd", "SHA256",
                        "/tr", timestamp, "/td", "SHA256", path], check=True)
        subprocess.run([tool, "verify", "/pa", "/all", "/tw", path], check=True)
    verify(root, thumbprint)
    return thumbprint
