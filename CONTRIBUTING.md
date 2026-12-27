# Contributing to attn

Thanks for your interest in contributing! Before you start, please read through this guide.

## Before You Start

**Open an issue first.** Before investing time in code, please open an issue to discuss your proposed change. This helps:

- Ensure the change aligns with the project's direction
- Avoid duplicate work
- Get early feedback on your approach

Not all contributions will be accepted. Opening an issue first sets expectations and saves everyone time.

## Getting Started

1. Fork the repository
2. Clone your fork
3. Install dependencies: Go 1.27+, Rust, Node.js 26+, pnpm. To use the tools
   under `blood/` or regenerate types, also install Clang 16+ and
   [Blood](https://github.com/anomalyco/blood), at the version in `workspace.blood`
4. Build and open a dev instance: `make dev`

## Development Workflow

Branch from and target `main` (never `next`, which is a read-only mirror of
`main`). Open your pull request ready for review with a scoped
conventional-commit title and a description of what users observe, and reference
the issue. See [Instances](docs/internal/instances.md) for development setup.

## Questions?

Open an issue with your question. We're happy to help.
