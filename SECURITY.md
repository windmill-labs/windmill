# Security policy

## Reporting a vulnerability

Report vulnerabilities privately through [GitHub security advisories](https://github.com/windmill-labs/windmill/security/advisories/new). Please don't open a public issue or pull request for them.

We want your reports. We read every valid report and fix real issues at any severity, including small ones. You don't need a CVE or a high score for us to take it seriously.

### What makes a good report

- One issue per report, reproduced on the [latest release](https://github.com/windmill-labs/windmill/releases/latest).
- The steps you ran, what you saw, and what an attacker gains.
- AI-assisted reports are fine if you have reproduced the issue yourself on a running instance.

We close reports that haven't been reproduced, or that describe intended behavior, such as code execution by users who are allowed to write scripts.

### We already scan with AI

We regularly run frontier AI models over the whole codebase, so an unverified finding from a general AI scan is probably one we already have or have ruled out. What helps us is what a scan misses. If we already know about an issue, we'll tell you and close the report as a duplicate.

## Severity

We set the final rating. Issues that require an account on the instance are unlikely to be rated above medium, unless they let the user gain privileges, cross a workspace boundary, escape a sandbox or read others' secrets.

## Credit, CVEs and advisories

**What to expect.** In the vast majority of cases, a valid report leads to a fix with the reporter credited in its commit message, and no CVE or advisory. Tell us if you'd rather not be named. When a fix is under embargo, we leave the credit out of the commit, since it would point to the issue, and add it to the pull request once the embargo ends.

**Low and medium.** We fix these as normal bugs, in regular releases. We don't request a CVE or publish an advisory for them, so please don't report an issue only to get one.

**High and critical.** We decide case by case whether to request a CVE and publish an advisory, which also credits the reporter.

We may still publish an advisory at any severity when users need to take action.

## Embargo

If we believe a high or critical issue isn't known beyond the reporter, it stays under embargo until a fix is released and users have had reasonable time to upgrade, normally up to 90 days after the release. Please don't publish details before then.
