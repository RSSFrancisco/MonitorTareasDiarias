# Guía rápida de MonitorTareasDiarias

Instala **Rust estable con Cargo** y abre una terminal en la carpeta del proyecto, donde está `Cargo.toml`.

- **macOS 14 o posterior** requiere las herramientas de línea de comandos de Xcode.
- **Windows** requiere las herramientas de compilación de C++ de Visual Studio.
- **Ubuntu** requiere las [dependencias de compilación de Linux](.github/workflows/build.yml). En Wayland, instala también PipeWire, `gstreamer1.0-pipewire` y el portal de captura de tu escritorio.

## 1. Crea el administrador

Ejecuta este comando una sola vez. La terminal te pedirá el usuario y una contraseña de al menos 12 caracteres.

```sh
cargo run --no-default-features --bin monitor-service -- init ./monitor-data
```

## 2. Inicia el servicio

Ejecuta el comando y deja abierta esa terminal.

```sh
cargo run --no-default-features --bin monitor-service -- run ./monitor-data
```

## 3. Abre la aplicación

En una segunda terminal, desde la misma carpeta, ejecuta este comando e inicia sesión con el administrador que creaste.

```sh
cargo run --bin monitor-desktop -- ./monitor-data
```

En **Captura**, selecciona una pantalla y presiona **Iniciar captura**. Consulta las imágenes del día en **Reportes**. En macOS, concede el permiso de pantalla en **Ajustes del Sistema → Privacidad y seguridad** si se solicita.

Para cerrar, sal de la aplicación y presiona `Ctrl+C` en la terminal del servicio. La base de datos y las capturas se conservan en `monitor-data`. En un equipo compartido, ejecuta el servicio con una cuenta del sistema dedicada y restringe el acceso al directorio `private`, donde se guarda SQLite.
