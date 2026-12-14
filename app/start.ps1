<#
.SYNOPSIS
    Автономный скрипт проверки окружения, сборки и запуска 3D-студии Doll Studio (Rust + egui + OpenGL glow).

.DESCRIPTION
    Выполняет полную проверку наличия Rust toolchain (rustc, cargo), проверяет присутствие
    бинарных 3D-ассетов (app/assets/*.bin), компилирует приложение и запускает его.
    Поддерживает принудительную полную пересборку (-ForceInstall / -ForceRebuild),
    режим отладки (-Debug), а также передачу CLI-флагов (--screenshot, --self-test).

.INVARIANTS_AND_SIDE_EFFECTS
    - Рабочая директория скрипта автоматически привязывается к корню проекта ($PSScriptRoot).
    - Не изменяет глобальные системные переменные окружения и не устанавливает пакеты глобально.
    - При наличии -ForceInstall очищает каталог target/ перед компиляцией.
    - Все артефакты сборки создаются исключительно внутри каталога target/.

.HISTORY_AND_ANTIPATTERNS
    - Анти-паттерн: запуск `cargo run` без проверки PATH для `%USERPROFILE%\.cargo\bin` на Windows
      приводил к ложной ошибке отсутствия Cargo. Скрипт явно добавляет стандартный путь Cargo в PATH
      текущей сессии при необходимости.
    - Анти-паттерн: использование неблокирующего запуска dev-серверов в автоматических проверках.
      Данное десктопное приложение запускается напрямую и корректно завершается при закрытии окна
      либо по завершении флагов --screenshot / --self-test.

.PARAMETER ForceInstall
    Очищает кэш сборки (`cargo clean`) и принудительно обновляет/пересобирает все зависимости.

.PARAMETER Release
    Собирает и запускает оптимизированную release-версию (по умолчанию: $true).

.PARAMETER ExtraArgs
    Дополнительные аргументы, передаваемые напрямую бинарнику (например, `--screenshot shots/now.png`).

.EXAMPLE
    .\start.ps1
    .\start.ps1 -ForceInstall
    .\start.ps1 -ExtraArgs @("--self-test", "selftest.json")
#>
param(
    [switch]$ForceInstall,
    [bool]$Release = $true,
    [string[]]$ExtraArgs = @()
)

$ErrorActionPreference = "Stop"
Set-Location -Path $PSScriptRoot

# Гарантируем доступность cargo/rustc из стандартного пользовательского пути
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path $cargoBin) -and ($env:PATH -notlike "*$cargoBin*")) {
    $env:PATH = "$cargoBin;$env:PATH"
}

Write-Host "[Doll Studio] Проверка системного окружения..." -ForegroundColor Cyan
$rustc = Get-Command rustc -ErrorAction SilentlyContinue
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if (-not $rustc -or -not $cargo) {
    Write-Error "Не найден Rust toolchain (rustc / cargo). Установите Rust через https://rustup.rs/ и повторите запуск."
    exit 1
}
Write-Host ("  rustc: " + (& rustc --version)) -ForegroundColor Gray
Write-Host ("  cargo: " + (& cargo --version)) -ForegroundColor Gray

# Проверка наличия обязательных 3D-ассетов
$requiredAssets = @("assets\base_model.bin", "assets\morph_targets.bin", "assets\simple_model.bin")
foreach ($asset in $requiredAssets) {
    if (-not (Test-Path (Join-Path $PSScriptRoot $asset))) {
        Write-Error "Отсутствует обязательный файл ассета: $asset"
        exit 1
    }
}

if ($ForceInstall) {
    Write-Host "[Doll Studio] Флаг -ForceInstall: очистка target/ и повторная загрузка зависимостей..." -ForegroundColor Yellow
    & cargo clean
    & cargo fetch
}

$buildArgs = @("build")
if ($Release) { $buildArgs += "--release" }

Write-Host "[Doll Studio] Сборка приложения..." -ForegroundColor Cyan
& cargo @buildArgs
if ($LASTEXITCODE -ne 0) {
    Write-Error "Сборка завершилась с ошибкой (код $LASTEXITCODE)."
    exit $LASTEXITCODE
}

$profileDir = if ($Release) { "release" } else { "debug" }
$exePath = Join-Path $PSScriptRoot "target\$profileDir\doll_studio.exe"
if (-not (Test-Path $exePath)) {
    Write-Error "Исполняемый файл не найден: $exePath"
    exit 1
}

Write-Host "[Doll Studio] Запуск: $exePath $($ExtraArgs -join ' ')" -ForegroundColor Green
& $exePath @ExtraArgs
exit $LASTEXITCODE
