# Contador Unificado de Consumo IA (Protocolo "spark 343")

Aplicación gráfica nativa de escritorio y CLI en **Rust** (`eframe` / `egui` + `egui_plot` + `Tokio` + `SQLx/SQLite WAL` + `notify`), compilable de forma nativa para **Windows 11**, **Arch Linux** y **macOS**, sin servidor web ni navegador.

Contabiliza y segrega el consumo de IA entre:
1. **Antigravity (`Gemini Pro`)** → `antigravity_gemini_pro`
2. **OpenCode + Bifrost (`Gemini`)** → `bifrost_opencode_gemini`
3. **OpenCode + Bifrost (`Claude`)** → `bifrost_opencode_claude`

---

## Requisitos Previos por Sistema Operativo

* **Windows 11:**
  ```powershell
  winget install Rustlang.Rustup
  ```
* **Arch Linux:**
  ```bash
  sudo pacman -S rustup base-devel libxkbcommon wayland mesa && rustup default stable
  ```
* **macOS:**
  ```bash
  brew install rustup && rustup-init
  ```
* **Bifrost AI Gateway (para OpenCode):**
  ```bash
  npm install -g @maximhq/bifrost
  ```

---

## Inicio Rápido

1. Copiar `.env.example` a `.env` (o configurarlo directamente desde la pestaña **Personalización y Claves** dentro de la app nativa) con claves **independientes** de Antigravity para `BIFROST_GEMINI_API_KEY` y `BIFROST_CLAUDE_API_KEY`.
2. Compilar y probar el workspace Rust:
   ```bash
   cargo test --workspace
   cargo build --workspace --release
   ```
3. Abrir la aplicación gráfica nativa (`contador-ia`):
   ```bash
   cargo run -p tracker-gui --release
   ```
   *(Opcional en segundo plano sin ventana gráfica: `contador-ia --headless`)*.
4. Iniciar **Bifrost** (`127.0.0.1:8080`) con `bifrost/config.json` y copiar `bifrost/opencode.example.json` hacia `~/.config/opencode/opencode.json`.
5. Consultar desde terminal con el binario nativo `cuota-local` (lee directo SQLite WAL):
   ```bash
   cargo run -p tracker-cli --release -- status --period month
   ```
