# Publishing Orisema Data

[Orisema/Orisema-Data](https://github.com/Orisema/Orisema-Data) on GitHub is the
primary repository. The default branch is `main`. The GitLab project
`CasMaster/rustdb` is the historical origin.

## Project metadata

- **Description** — Experimental local PostgreSQL client and SQL workbench built with Rust and React.
- **License** — AGPL-3.0-only.
- **Packages** — `orisema-data-core`, `orisema-data-server` and `orisema-data-web`.
- **Runtime compatibility** — Keep the existing image, service and volume names
  and the original encryption key. See [upgrade safety](upgrade-safety.md).

## Before publishing

1. Follow [the contribution workflow](../CONTRIBUTING.md). Review the diff for
   secrets and local files. Keep credentials out of remote URLs and follow
   [the security policy](../SECURITY.md) for private reports.
2. After human review and merge, check [GitHub Actions](https://github.com/Orisema/Orisema-Data/actions/workflows/ci.yml)
   on the exact candidate commit. CI builds the container without pushing it.
3. Complete the [release checklist](release-checklist.md), including a clean
   installation, backup restoration and an upgrade with existing encrypted connections.
4. Match the proposed tag to the workspace and frontend versions and the
   [changelog](../CHANGELOG.md). Include migration notes and the local-only,
   single-operator limitations in the release description. Obtain maintainer
   approval before tagging or publishing a GitHub release.

The application has local login but lacks general RBAC and a full audit trail. Keep it on a
trusted workstation and never advertise it for shared or public deployments.
