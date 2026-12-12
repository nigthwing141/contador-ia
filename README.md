# Contador Unificado de Consumo IA (Protocolo "spark 343")

Backend y CLI en **Rust** (`Axum` + `Tokio` + `SQLx/SQLite WAL` + `notify`) para contabilizar y segregar el consumo de IA entre:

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
  sudo pacman -S rustup base-devel && rustup default stable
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

1. Copiar `.env.example` a `.env` y colocar claves **independientes** de Antigravity para `BIFROST_GEMINI_API_KEY` y `BIFROST_CLAUDE_API_KEY`.
2. Compilar y probar el workspace Rust:
   ```bash
   cargo test --workspace
   cargo build --workspace --release
   ```
3. Iniciar el servidor contador (`127.0.0.1:8090`):
   ```bash
   cargo run -p tracker-server --release
   ```
4. Iniciar **Bifrost** (`127.0.0.1:8080`) con `bifrost/config.json` y copiar `bifrost/opencode.example.json` hacia `~/.config/opencode/opencode.json`.
5. Abrir el dashboard en `http://127.0.0.1:8090/` o consultar desde terminal:
   ```bash
   cargo run -p tracker-cli --release -- status --period month
   ```
