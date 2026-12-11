# CI workflow (parked)

`github-actions-ci.yml` is the GitHub Actions workflow that tests the app and builds the macOS `.dmg` and Windows
`.msi`/`.exe` installers. It lives here instead of `.github/workflows/` because the token that publishes this
repository to GitHub doesn't have the `workflow` scope, and GitHub refuses pushes that add workflow files without it.

To turn CI on, give that token the `workflow` scope (fine-grained tokens: **Workflows: read and write**), then:

```sh
mkdir -p .github/workflows
git mv ci/github-actions-ci.yml .github/workflows/ci.yml
```
