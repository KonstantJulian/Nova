# Nova
NOVA Launcher is an independent Linux desktop app for managing Minecraft Java Edition. It works with Prism Launcher to organize profiles, versions and mod loaders, and helps users discover and manage mods, modpacks, shaders, resource packs and datapacks through Modrinth and, with approved access, CurseForge.

# NOVA Launcher

**A modern Minecraft Java Edition management platform for Linux.**

[![Platform](https://img.shields.io/badge/Platform-Linux-blue?logo=linux)](https://www.linux.org/)
[![Rust](https://img.shields.io/badge/Backend-Rust-orange?logo=rust)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Framework-Tauri%202-blue?logo=tauri)](https://tauri.app/)
[![React](https://img.shields.io/badge/Frontend-React-61DAFB?logo=react)](https://react.dev/)
[![TypeScript](https://img.shields.io/badge/Language-TypeScript-3178C6?logo=typescript)](https://www.typescriptlang.org/)

NOVA Launcher is an independent desktop application for Linux that aims to provide a centralized environment for managing Minecraft Java Edition installations, profiles and community content.

The project combines a native Rust backend with a React and TypeScript frontend, powered by Tauri 2. Its primary objective is to simplify Minecraft instance management and provide a foundation for integrating content providers such as Modrinth and CurseForge.

---

## Table of Contents

- [Overview](#overview)
- [Core Features](#core-features)
- [Architecture](#architecture)
- [Technology Stack](#technology-stack)
- [Requirements](#requirements)
- [Installation](#installation)
- [Development](#development)
- [Content Provider Integration](#content-provider-integration)
- [Security](#security)
- [Roadmap](#roadmap)
- [Contributing](#contributing)
- [License](#license)
- [Disclaimer](#disclaimer)

---

## Overview

Minecraft management can become increasingly complex when working with multiple game versions, mod loaders, modifications, resource packs and separate installations.

NOVA is designed to consolidate these workflows into a single desktop application.

The application uses Prism Launcher as its underlying Minecraft instance management environment and aims to extend the experience through additional management interfaces and content discovery capabilities.

### Project Objectives

- Provide centralized Minecraft profile management.
- Simplify instance creation and configuration.
- Support popular Minecraft mod loaders.
- Integrate established Minecraft content platforms.
- Provide convenient local content management.
- Maintain a modern, consistent Linux desktop experience.

NOVA is an independent project developed by **KonstantJulian**.

---

## Core Features

> Development status: NOVA 0.9.0 is an early development release. Some frontend workflows and integrations are still being implemented and tested.

### 01. Instance Management

Integration with Prism Launcher for accessing and managing Minecraft instances.

Target functionality:

- Instance enumeration and organization.
- Profile creation and renaming.
- Minecraft version selection.
- Mod loader configuration.
- Instance launching.
- Profile directory access.

### 02. Mod Loader Support

Support for the following Minecraft environments:

| Loader | Status |
|---|---|
| Vanilla | Supported target |
| Fabric | Integration implemented |
| Forge | Integration implemented |
| NeoForge | Integration implemented |
| Quilt | Integration implemented |

Available versions are retrieved through the respective official services where supported.

### 03. Content Management

NOVA includes backend foundations for managing Minecraft content.

Supported content categories:

- Mods
- Modpacks
- Shaders
- Resource Packs
- Datapacks
- Minecraft Java Worlds

Planned functionality includes content discovery, compatibility information, installation, dependency handling and local file management.

### 04. Content Provider Integration

**Modrinth**

Integration with the Modrinth API for discovering Minecraft community content.

Intended functionality:

- Project search.
- Version information.
- File downloads.
- Mod dependency handling.
- Modpack installation.

**CurseForge**

Planned integration through the official CurseForge API.

Access depends on API approval and compliance with the applicable developer terms.

### 05. Native Desktop Experience

- Modern desktop interface.
- Dark visual design.
- Centralized application navigation.
- Native Rust backend.
- Local filesystem integration.
- Application logging and diagnostics.

---

## Architecture

NOVA follows a frontend/backend architecture.

```text
NOVA Launcher
│
├── Frontend
│   ├── React
│   ├── TypeScript
│   ├── Vite
│   └── CSS
│
├── Desktop Runtime
│   └── Tauri 2
│
├── Native Backend
│   ├── Rust
│   ├── Prism Integration
│   ├── Content Management
│   ├── Download Management
│   └── Provider APIs
│
└── External Services
    ├── Prism Launcher
    ├── Modrinth API
    ├── CurseForge API
    ├── Fabric API
    ├── Quilt API
    └── Mojang Version Manifest
```

### Frontend

The frontend is responsible for:

- Application navigation.
- UI components.
- User interaction.
- Search interfaces.
- Profile presentation.
- Application settings.

### Backend

The Rust backend handles:

- Filesystem operations.
- Prism Launcher integration.
- Minecraft profile operations.
- API requests.
- Download management.
- Content installation.
- File validation.

### Communication

Tauri IPC connects frontend operations to native Rust commands.

This architecture keeps system-level operations outside the web frontend and allows NOVA to use native desktop functionality.

---

## Technology Stack

| Component | Technology |
|---|---|
| Backend | Rust |
| Desktop Framework | Tauri 2 |
| Frontend | React |
| Programming Language | TypeScript |
| Build Tool | Vite |
| Styling | CSS |
| Package Manager | npm |
| Rust Build System | Cargo |
| Desktop Webview | WebKitGTK |

---

## Requirements

NOVA is primarily developed and tested for Linux.

Required development tools:

- Linux x86_64
- Node.js
- npm
- Rust
- Cargo
- Tauri 2 Linux dependencies
- Prism Launcher
- Minecraft Java Edition

Arch Linux and EndeavourOS are the primary development environments.

For additional system dependencies, refer to the official Tauri documentation:

https://v2.tauri.app/start/prerequisites/

---

## Installation

### Clone Repository

```bash
git clone https://github.com/KonstantJulian/nova.git
cd nova
```

### Install Dependencies

```bash
npm install
```

### Start Development Environment

```bash
npm run tauri dev
```

### Build Production Application

```bash
npm run tauri build
```

### Validate Rust Backend

```bash
cargo check --manifest-path src-tauri/Cargo.toml
```

---

## Content Provider Integration

NOVA is designed to integrate with established Minecraft content platforms.

| Provider | Integration |
|---|---|
| Modrinth | API integration |
| CurseForge | API access required |
| Mojang | Minecraft version metadata |
| Fabric | Loader metadata |
| Quilt | Loader metadata |

Official services:

- https://modrinth.com/
- https://www.curseforge.com/minecraft
- https://fabricmc.net/
- https://quiltmc.org/

All integrations must comply with the respective platform terms, rate limits and authorization requirements.

---

## Security

Security and data integrity are important development considerations.

NOVA aims to implement:

- Restricted download sources.
- HTTPS-based external requests.
- Download validation.
- File integrity checks where metadata is available.
- Safe handling of imported archives.
- Local storage of API credentials.
- No committed API secrets or private credentials.

CurseForge API credentials must be obtained through the official authorization process.

---



## Contributing

NOVA is an independent development project.

Bug reports, technical feedback and contributions are welcome.

Before submitting changes:

1. Check existing issues.
2. Describe the proposed modification.
3. Keep changes focused and documented.
4. Test frontend and backend functionality.
5. Avoid committing API keys, credentials or personal configuration files.

For major changes, open an issue before submitting a pull request.

---

## License

This project is licensed under the MIT License.

See [LICENSE](LICENSE) for details.

The license applies to the original NOVA source code. Third-party dependencies and external content remain subject to their respective licenses and terms.

---

## Disclaimer

NOVA Launcher is an independent open-source project.

It is not affiliated with, endorsed by or officially connected to Mojang Studios, Microsoft, Prism Launcher, Modrinth, CurseForge or Overwolf.

Minecraft is a trademark of Mojang Studios. All third-party trademarks and content belong to their respective owners.

---

## Project Information

| Property | Value |
|---|---|
| Project | NOVA Launcher |
| Developer | KonstantJulian |
| Current Version | 0.9.0 |
| Primary Platform | Linux |
| License | MIT |
| Development Status | Early Development |
| Repository | [GitHub](https://github.com/KonstantJulian/nova) |

**NOVA Launcher — Engineered for a better Minecraft management experience.**

Developed by **KonstantJulian**.
