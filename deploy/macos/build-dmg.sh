#!/bin/bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin || $# -gt 1 ]]; then
    printf 'Uso en macOS: bash deploy/macos/build-dmg.sh [directorio-de-binarios]\n' >&2
    exit 1
fi

package_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$package_dir/../.." && pwd)"
arch="$(uname -m)"
case "$arch" in
    arm64) rust_target=aarch64-apple-darwin ;;
    x86_64) rust_target=x86_64-apple-darwin ;;
    *) printf 'Arquitectura de Mac incompatible: %s\n' "$arch" >&2; exit 1 ;;
esac

if [[ $# -eq 0 ]]; then
    if ! command -v cargo >/dev/null; then
        printf 'Instala Rust estable con Cargo y vuelve a ejecutar el empaquetado.\n' >&2
        exit 1
    fi
    cd "$project_dir"
    MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --release --bins \
        --target "$rust_target" --target-dir "$project_dir/target"
    bin_dir="$project_dir/target/$rust_target/release"
else
    bin_dir="$1"
fi

for binary in monitor-desktop monitor-service; do
    if [[ ! -x "$bin_dir/$binary" ]] || ! lipo -verify_arch "$arch" "$bin_dir/$binary"; then
        printf 'Falta el ejecutable %s compilado para %s.\n' "$bin_dir/$binary" "$arch" >&2
        exit 1
    fi
done

output_dir="$project_dir/dist"
output_name="MonitorTareasDiarias-macOS-$arch.dmg"
mkdir -p "$output_dir"
stage="$(mktemp -d "$output_dir/.monitor-dmg.XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT

volume="$stage/volumen"
app="$volume/MonitorTareasDiarias.app"
helper="$app/Contents/Helpers/monitor-service"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers"
install -m 0644 "$package_dir/Info.plist" "$app/Contents/Info.plist"
install -m 0755 "$bin_dir/monitor-desktop" "$app/Contents/MacOS/monitor-desktop"
install -m 0755 "$bin_dir/monitor-service" "$helper"
install -m 0755 "$package_dir/start-monitor.command" "$volume/Iniciar monitor.command"
install -m 0644 "$project_dir/LICENSE" "$volume/LICENSE.txt"
ln -s /Applications "$volume/Applications"

cat > "$volume/LEEME.txt" <<'EOF'
MonitorTareasDiarias para macOS

1. Arrastra MonitorTareasDiarias.app a Aplicaciones.
2. Abre «Iniciar monitor.command». Guarda una copia del lanzador junto a
   tus documentos para usarlo después de expulsar la imagen de disco.
3. La primera vez, crea el usuario administrador en la terminal.
   Cuando se abra el monitor, inicia sesión y activa la captura en la app.
   macOS puede pedir permiso en Ajustes del Sistema → Privacidad y seguridad.

El modo de prueba usa la cuenta actual de macOS. Los reportes se guardan en
~/Library/Application Support/MonitorTareasDiarias. Para un equipo compartido,
configura el servicio con una cuenta de sistema dedicada.

Esta compilación usa una firma local y carece de notarización de Apple.
EOF

# El código auxiliar se firma antes de sellar el paquete que lo contiene.
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - --timestamp=none "$helper"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict "$helper"
codesign --verify --deep --strict "$app"
"$helper" --help >/dev/null

# Genera la imagen sin montar un volumen de disco intermedio.
hdiutil makehybrid -hfs -hfs-volume-name MonitorTareasDiarias -o "$stage/volume.dmg" "$volume"
hdiutil convert "$stage/volume.dmg" -format UDZO -o "$stage/$output_name"
hdiutil verify "$stage/$output_name"
mv -f "$stage/$output_name" "$output_dir/$output_name"
printf 'DMG verificado: %s\n' "$output_dir/$output_name"
