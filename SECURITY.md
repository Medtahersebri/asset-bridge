# Security Policy

## Reporting a Vulnerability

**Please do not open a public GitHub Issue for security vulnerabilities.**

Asset Bridge parses untrusted third-party archives and asset files (`.orbx`, `.sbsar`, `.uasset`, `.glb`, `.obj`, `.zip` plugins) and executes local HTTP/IPC and DCC connector bridges. If you discover a security issue (such as Zip Slip / path traversal, command injection in generated DCC scripts, or CSRF/origin bypass on the local server):

1. Report it privately using **[GitHub Security Advisories](https://github.com/Medtahersebri/asset-bridge/security/advisories/new)**.
2. Include a clear description, reproduction steps or proof-of-concept file, and potential impact.

## What to Expect

- **Acknowledgment:** Within 48 hours of your report.
- **Fix & Disclosure:** We will work on a private fix before any public disclosure and credit you in the advisory (unless you prefer to remain anonymous).

## Supported Versions

Asset Bridge is currently in early preview (`v0.1.x`). Security fixes are applied to `main` and shipped in the latest `v0.1.x` release.
