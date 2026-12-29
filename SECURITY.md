# Security policy

## Supported versions

Only the latest release receives security fixes.

## Reporting a vulnerability

Use [the private vulnerability form](https://github.com/elfenomenokim/yhfolio/security/advisories/new) rather than an issue. Include the version, operating system, steps using made-up inputs, and what could happen. Do not send a cookie, browser profile, real portfolio export or broker file.

## Scope

Report credential exposure, requests to the wrong destination or account,
a preview that unexpectedly writes, or a change incorrectly reported as confirmed.

Saving changes to a signed-in portfolio after confirmation is an intended feature.
Local session cookies are unencrypted by design. Protect the state directory as you would a password.
A Yahoo refusal or interface change on its own is not a vulnerability.
Use regular issues for those, with private information removed.
