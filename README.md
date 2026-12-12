# Contador Unificado de Consumo IA (Protocolo "spark 343")

Aplicación gráfica nativa de escritorio y CLI en **Rust** (`eframe` / `egui` + `egui_plot` + `Tokio` + `SQLx/SQLite WAL` + `notify`), compilable de forma nativa para **Windows 11**, **Arch Linux** y **macOS**, sin servidor web ni navegador.

Contabiliza y segrega el consumo de IA en **2 gestores principales**:
1. **Antigravity (`Gemini Pro`)** → `antigravity_gemini_pro`
2. **OpenCode + Bifrost (Gestor Unificado)** → diferencia internamente cada modelo de IA:
   * **Google Gemini** (`bifrost_opencode_gemini`)
   * **Anthropic Claude** (`bifrost_opencode_claude`)

---

## Requisitos Previos por Sistema Operativo

* **Windows 11:**
  ```powershell
  winget install Rustlang.Rustup
  winget install Microsoft.VisualStudio.2022.BuildTools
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

## Cómo Iniciar el Programa

### Opción A: Ventana Gráfica Nativa (`contador-ia`)
* **Windows 11 (doble clic):** Ejecuta `Iniciar Contador IA.bat` en la raíz del proyecto, o desde PowerShell:
  ```powershell
  cd "C:\Users\loco-\OneDrive\Documentos\Dev\contador IA"
  .\target\release\contador-ia.exe
  ```
* **Linux / macOS:**
  ```bash
  ./target/release/contador-ia
  ```
* **Modo en segundo plano sin ventana (`--headless`):**
  ```bash
  ./target/release/contador-ia --headless
  ```

### Opción B: CLI Nativa en Terminal (`cuota-local`)
Accede directamente a SQLite WAL sin abrir la interfaz ni requerir servidor:
```bash
./target/release/cuota-local sync
./target/release/cuota-local status --period month
./target/release/cuota-local budget bifrost-opencode-claude --limit-usd 25 --alert-pct 85
```

---

## Cómo Personalizarlo (Visual y Funcionalmente)

Toda la personalización visual se realiza en vivo desde la pestaña **⚙ Personalización y Claves** y se guarda de forma persistente en la tabla `ui_settings` de SQLite (`data/usage.db`):

1. **Tema de interfaz:** Cambia entre **Oscuro**, **Claro** o **Alto Contraste**.
2. **Escala visual (UI Scale):** Slider de `0.90x` a `1.40x` para ajustar el tamaño de textos, tarjetas y gráficas según la resolución de tu monitor.
3. **Colores por gestor y tipo de modelo:** Selectores RGB/Hex independientes para:
   * **Antigravity** (por defecto `#38BDF8`)
   * **OpenCode (Gemini)** (por defecto `#34D399`)
   * **OpenCode (Claude)** (por defecto `#F59E0B`)
   Estos colores se aplican automáticamente a las tarjetas, barras de progreso, barras comparativas y líneas diarias.
4. **Detalle de tarjetas y métricas de gráficas:**
   * En **⚙ Personalización y Claves**, activa/desactiva *"Mostrar tokens en caché dentro de las tarjetas"*.
   * En **📊 Panel y Gráficas**, alterna la métrica de los gráficos entre **Tokens** y **Costo (USD)**, y cambia el período entre **Hoy**, **Mes actual** e **Histórico**.
5. **Presupuestos y alertas:** Edita el **Límite mensual (USD)** y el **Umbral de alerta (%)** para cada flujo. Al superar el umbral, la tarjeta muestra una alerta visual automática.
6. **Tarifas por modelo (`model_rates`):** Ajusta los precios por millón de tokens (*Entrada*, *Salida* y *Caché*) directamente en la tabla de tarifas sin recompilar el programa.
7. **Credenciales aisladas (`.env`):** Configura `BIFROST_GEMINI_API_KEY` y `BIFROST_CLAUDE_API_KEY` (campos enmascarados) exclusivamente para **OpenCode + Bifrost**. Antigravity no requiere API key aquí: solo lee sus sesiones locales (`ANTIGRAVITY_BRAIN_DIR`).

---

## Enlace con Bifrost y OpenCode

1. Inicia **Bifrost** (`127.0.0.1:8080`) usando `bifrost/config.json`.
2. Copia los bloques `bifrost-gemini` y `bifrost-claude` de `bifrost/opencode.example.json` dentro de `~/.config/opencode/opencode.json`.
3. Mientras `contador-ia` (o `contador-ia --headless`) esté abierto, recibe la telemetría en `http://127.0.0.1:8090/ingest/bifrost` sin exponer puertos ni portal web.
