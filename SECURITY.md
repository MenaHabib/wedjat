# Security policy

## Reporting a vulnerability

Please report security issues **privately**, not in public issues. Use GitHub's private vulnerability reporting: on the
repository's **Security** tab, choose **Report a vulnerability**. If that option is not available, contact the
maintainer through <https://github.com/MenaHabib> and ask for a private channel.

Include the affected version, the steps to reproduce, and the impact you observed. You will get an acknowledgement as soon
as possible, and a fix or mitigation plan once the issue is confirmed.

## Scope

Wedjat opens and parses untrusted files: documents, archives, email stores and images. Bugs that allow code execution,
memory corruption, path traversal (for example when extracting from archives), excessive resource use from crafted files,
or reading outside the locations being searched are all in scope.

## Supported versions

Wedjat is pre-release. Security fixes go into the latest release only.
