# Security policy

## Supported versions

SeqFolder Diff is in pre-alpha. Only the latest commit on `main` is supported for security
fixes.

## Reporting a vulnerability

Please report vulnerabilities privately: use GitHub's
[private vulnerability reporting](https://github.com/wevelostdancin/seqfolder-diff/security/advisories/new).
Do not open a public issue for a security problem.

Include what you can: affected version or commit, operating system, reproduction steps,
affected files, and the impact you expect. Do not attach real research data or secrets; use a
minimal synthetic example instead.

The maintainer will acknowledge the report and discuss a fix and disclosure with you.

## What is in scope

SeqFolder Diff reads local files and writes a manifest or a report. Reports about path handling,
manifest parsing, symlinks, unexpected writes outside the chosen report path, or a verification
result that incorrectly says a file is unchanged are security-relevant. The tool does not make
network requests or execute uploaded code.
