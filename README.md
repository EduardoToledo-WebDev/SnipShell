<p align="center">
  <img src="apps/snipshell-mac/src-tauri/icons/128x128@2x.png" alt="SnipShell Logo" width="128" height="128" />
</p>

<h1 align="center">SnipShell</h1>

<p align="center">
  <strong>Terminal de escritorio nativa para macOS construida en Rust + Tauri v2, con bloques de comandos, SSH multiplexado, Snipnote integrado y visor de artefactos Markdown.</strong>
</p>

<p align="center">
  <img alt="Platform" src="https://img.shields.io/badge/macOS-Apple%20Silicon-0a84ff?style=flat-square" />
  <img alt="Rust" src="https://img.shields.io/badge/Rust-Tauri%20v2-orange?style=flat-square" />
  <img alt="License" src="https://img.shields.io/badge/License-MIT-green?style=flat-square" />
</p>

---

## Descarga e Instalación

<p>
  <a href="https://github.com/EduardoToledo-WebDev/SnipShell/releases/download/v0.1.0/SnipShell_0.1.0_aarch64.dmg">
    <img alt="Descargar para macOS" src="https://img.shields.io/badge/Descargar%20para%20macOS-Apple%20Silicon%20(.dmg)-0a84ff?style=for-the-badge&logo=apple&logoColor=white" />
  </a>
  <img alt="Linux Próximamente" src="https://img.shields.io/badge/Linux-Pr%C3%B3ximamente-6e7681?style=for-the-badge&logo=linux&logoColor=white" />
  <img alt="Windows Próximamente" src="https://img.shields.io/badge/Windows-Pr%C3%B3ximamente-6e7681?style=for-the-badge&logo=windows&logoColor=white" />
</p>

1. Haz clic en **Descargar para macOS** para bajar `SnipShell_0.1.0_aarch64.dmg` (o revisa todas las versiones en [Releases](https://github.com/EduardoToledo-WebDev/SnipShell/releases)).
2. Abre el `.dmg` y arrastra **SnipShell.app** a tu carpeta **Aplicaciones**.

> **Nota sobre macOS Gatekeeper:** Como la aplicación aún no está firmada con certificado de Apple Developer, si macOS bloquea la apertura ejecuta en la terminal:
> ```bash
> xattr -cr /Applications/SnipShell.app
> ```

---

## Características Principales

* **Bloques de Comandos + PTY Real:**
  * Los comandos estándar (`git`, `pnpm`, `docker ps`, `nginx -t`, pipes) corren en bloques limpios con colores ANSI, duración en vivo, código de salida y botones para copiar **Cmd**, **Out**, **Todo** o guardar en **Snip**.
  * Las herramientas interactivas y agentes de IA en CLI (`agy`, `claude`, `opencode`, `codex`, `vim`, `psql`, `sudo`, `docker exec -it`) cambian automáticamente a una sesión PTY real (`portable-pty` + `xterm.js`) con buffer UTF-8 seguro y redimensionamiento automático.
* **SSH con Túnel `ControlMaster` Seguro:**
  * CRUD completo de hosts SSH (`⌘H`) con detección automática de llaves privadas en `~/.ssh/` y `~/Downloads` (`.pem`/`.key`) y auditoría `chmod 600`.
  * Al conectarte a un servidor (con llave o contraseña), **SnipShell** mantiene un túnel OpenSSH `ControlMaster` cifrado para ejecutar comandos en **bloques remotos**, navegar archivos remotos, inspeccionar contenedores Docker remotos, ver procesos/puertos remotos y medir la latencia RTT en tiempo real.
* **Snipnote Integrado (`snip-core` + `snip-cli`):**
  * Base de datos SQLite en modo WAL (`~/.local/share/snipnote/snipnote.db`) compartida entre la app de escritorio y el binario CLI `snip` (portable para servidores).
  * Sigilos rápidos (`@alias` para SSH, `!alias` para snippets), `snip ""` para guardar el último comando y plantilla de variables `{{var:default}}`.
* **Visor de Documentos Markdown y Mermaid (`preview <archivo.md>`):**
  * Abre archivos `.md` (locales o remotos por SSH) en una pestaña dedicada con tablas, bloques de código (`Copiar` / `▶ Run`), diagramas **Mermaid** en SVG y auto-recarga en vivo.
* **Barra Lateral Translúcida y Redimensionable (`⌘B`):**
  * Tres secciones colapsables y ajustables: **Archivos**, **Snippets** y **Rutas frecuentes (`z`)**.
* **Herramientas Integradas:**
  * **Visor Docker (`⌘D`):** Contenedores, detalles, `Exec sh`, `Logs`, `Start/Stop/Restart`.
  * **Monitor de Procesos (`⌘M`):** Micro-medidor CPU/RAM en barra superior + tabla gráfica con `Kill`.
  * **Inspector de Puertos (`⌘P` / `ports`):** Puertos TCP escuchando (`lsof` en macOS / `ss` en Linux remoto).
* **Configuración, Temas, Accesibilidad e i18n (`⌘,`):**
  * 7 temas (oscuros y claros), personalización de colores y tipografía, alto contraste, movimiento reducido, foco visible, anuncios `aria-live` e idioma **Español / English** con vista previa en vivo.
* **Comportamiento Nativo macOS:**
  * Barra unificada con doble clic para maximizar/restaurar, botón rojo (`×`) que mantiene la app viva en el Dock, confirmación al cerrar pestañas con procesos activos y limpieza completa al salir (`⌘Q`).

---

## Arquitectura del Proyecto

```text
SnipShell/
├── Cargo.toml                  # Workspace Rust (snip-core, snip-cli, my-shell)
├── crates/
│   ├── snip-core/              # SQLite WAL, modelos, parser clap, escáner SSH, plantillas
│   ├── snip-cli/               # Binario CLI standalone `snip` para macOS y servidores Linux
│   └── my-shell/               # Shell TUI alternativa basada en ratatui
└── apps/
    └── snipshell-mac/          # App de escritorio macOS (Tauri v2 + xterm.js + marked + mermaid)
```

---

## Atajos de Teclado

| Atajo | Acción |
| :--- | :--- |
| `⌘T` | Nueva pestaña |
| `⌘W` | Cerrar pestaña actual (con confirmación si hay proceso activo) |
| `⌘B` | Mostrar / ocultar barra lateral |
| `⌘G` | Abrir Snipnote |
| `⌘H` | Abrir Hosts SSH |
| `⌘D` | Abrir Contenedores Docker |
| `⌘M` | Abrir Monitor de Procesos |
| `⌘P` | Abrir Puertos Activos |
| `⌘,` | Abrir Configuración y Accesibilidad |
| `Tab` | Autocompletar comando, subcomando, `@alias`, `!snippet` o ruta |

---

## Compilación en macOS (Apple Silicon)

### Requisitos
* Xcode Command Line Tools (`xcode-select --install`)
* Rust & Cargo (`rustup`)
* Node.js + `pnpm`

### Build de la app de escritorio (`SnipShell.app`)
```bash
cd apps/snipshell-mac
pnpm install
pnpm tauri build
```

El bundle generado quedará en:
`apps/snipshell-mac/src-tauri/target/release/bundle/macos/SnipShell.app`

### Build de la CLI (`snip-cli`)
```bash
cargo build --release -p snip-cli
```

---

## Roadmap

* [x] **macOS (Apple Silicon):** App nativa `SnipShell.app` + `snip-cli`
* [ ] **Linux:** Empaquetado `.AppImage` / `.deb` / `.rpm` y adaptación de métricas/puertos
* [ ] **Windows:** Soporte PTY con ConPTY y empaquetado `.msi` / `.exe`

---

## Licencia

Distribuido bajo la licencia **MIT**. Consulta [LICENSE](LICENSE) para más información.
