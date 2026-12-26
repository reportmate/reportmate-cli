# reportmate-cli

`reportmateutil` is the admin command-line interface for ReportMate: one
cross-platform Rust binary that talks to the ReportMate API over HTTPS and
prints a table or JSON. It is named `reportmateutil` so that `reportmate` stays
the name of the ReportMate app, which bundles it.

It is an admin tool, not an agent. It collects nothing from the machine it runs
on; the device agents are `reportmate-client-mac` and `reportmate-client-win`.

## What it does

- Covers the `/api/v1` surface: fleet and device reads, module reports,
  applications usage and distribution, certificates, system, security, identity
  and management reports, fleet-wide log sweeps, events and ingest failures,
  dashboard and insight cards, inventory state, health and metrics, API keys,
  usage-history, installs, certificate and orphan maintenance, and org
  settings. `module` reaches any GET route under `/api/v1/`, and `raw` reaches
  any path with any method. Some of these commands are not yet in a release; see
  [[Commands]].
- Configures itself. The endpoint and credential come from the environment, the
  ReportMate app's saved connection, an Entra sign-in through `az`, the device
  runner's preferences, or an AWS deployment's Secrets Manager, in that order.
  `reportmateutil config` shows what it found.
- Prints JSON for scripts and agents with `--output json`; errors go to stderr
  with a non-zero exit code.
- Tracks the API: a contract test fails when the copy of the API's OpenAPI
  document in `tests/openapi.json` has an operation or query parameter the CLI
  cannot send, and a weekly workflow refreshes that copy.

Downloads are on the
[Releases page](https://github.com/reportmate/reportmate-cli/releases).

## Pages

| Page | What is on it |
|---|---|
| [[Getting Started]] | Zero to a first query |
| [[Installation]] | Release assets, the macOS package, building from source |
| [[Commands]] | Every command, subcommand and flag, with the request each sends |
| [[Configuration]] | How the endpoint and credential are resolved, and every environment variable |
| [[Authentication]] | Credential types, headers, and the scope each command needs |
| [[Output Formats]] | Table, JSON and text output, streams, exit codes |
| [[Development]] | Build, test, the contract tests, releases |
| [[Troubleshooting]] | Failure modes with their actual error text |

## Where it sits

| Repo | Wiki | What it is |
|---|---|---|
| [reportmate-api](https://github.com/reportmate/reportmate-api) | [wiki](https://github.com/reportmate/reportmate-api/wiki) | FastAPI ingest and query backend; every command here calls it |
| [reportmate-app-web](https://github.com/reportmate/reportmate-app-web) | [wiki](https://github.com/reportmate/reportmate-app-web/wiki) | Next.js dashboard |
| [reportmate-app-swift](https://github.com/reportmate/reportmate-app-swift) | [wiki](https://github.com/reportmate/reportmate-app-swift/tree/main/wiki) | ReportMate for Mac, which bundles `reportmateutil` |
| [reportmate-app-csharp](https://github.com/reportmate/reportmate-app-csharp) | [wiki](https://github.com/reportmate/reportmate-app-csharp/tree/main/wiki) | ReportMate for Windows, which bundles `reportmateutil` |
| [reportmate-client-win](https://github.com/reportmate/reportmate-client-win) | [wiki](https://github.com/reportmate/reportmate-client-win/wiki) | Windows agent, `managedreportsrunner` |
| [reportmate-client-mac](https://github.com/reportmate/reportmate-client-mac) | [wiki](https://github.com/reportmate/reportmate-client-mac/wiki) | macOS agent, `managedreportsrunner` |
| [reportmate-cli](https://github.com/reportmate/reportmate-cli) | [wiki](https://github.com/reportmate/reportmate-cli/wiki) | This admin CLI, `reportmateutil` |
| [reportmate-mcp](https://github.com/reportmate/reportmate-mcp) | [wiki](https://github.com/reportmate/reportmate-mcp/wiki) | MCP server exposing the fleet to AI agents |
| [terraform-azurerm-reportmate](https://github.com/reportmate/terraform-azurerm-reportmate) | [wiki](https://github.com/reportmate/terraform-azurerm-reportmate/wiki) | Azure deployment module |
| [terraform-aws-reportmate](https://github.com/reportmate/terraform-aws-reportmate) | [wiki](https://github.com/reportmate/terraform-aws-reportmate/wiki) | AWS deployment module |
| [selfhosted-docker-reportmate](https://github.com/reportmate/selfhosted-docker-reportmate) | [wiki](https://github.com/reportmate/selfhosted-docker-reportmate/wiki) | Docker Compose stack |
| [reportmate-website](https://github.com/reportmate/reportmate-website) | [wiki](https://github.com/reportmate/reportmate-website/wiki) | Marketing site, reportmate.app |

## License

AGPL-3.0-or-later. A commercial license is available; see
`COMMERCIAL-LICENSE.md` in the repo.
