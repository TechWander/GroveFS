# Security policy

## Supported versions

GroveFS releases are cut from the `master` branch. The current baseline is `2.0.0`
(tag `v2.0`; prebuilt Linux binaries on the `dist/v2.0` branch). Security fixes are
applied to the latest `master` branch and shipped with the next release. The previous
tag (`v1.0`), the `0.1.0` source baseline it carries, and downstream forks may not
receive backports.

## Reporting a vulnerability

Please report security vulnerabilities privately through GitHub Security Advisories:

https://github.com/TechWander/GroveFS/security/advisories/new

If private advisories are unavailable, open a minimal issue that asks the maintainers to establish a private contact channel. Do not include exploit details, credentials, tokens, or user data in a public issue.

A useful private report includes:

- The affected component and version or commit.
- The deployment tier and relevant configuration, with secrets removed.
- Minimal reproduction steps.
- Expected and actual security impact.
- Whether the issue is already public or has been exploited.

## Please do not

- Publicly disclose a vulnerability before a fix or mitigation is available.
- Include real API keys, tokens, passwords, roster keys, join keys, or user data.
- Run destructive tests against systems you do not own or administer.

## Handling of reports

Maintainers will triage the report, ask for missing reproduction details if needed, and coordinate a fix and disclosure timeline. This project does not offer a bug bounty.
