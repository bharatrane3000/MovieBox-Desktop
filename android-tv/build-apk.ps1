param(
    [string]$SdkRoot = $(if ($env:ANDROID_HOME) { $env:ANDROID_HOME } elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT } else { Join-Path $env:LOCALAPPDATA "Android\Sdk" }),
    [string]$NdkRoot = $(if ($env:ANDROID_NDK_HOME) { $env:ANDROID_NDK_HOME } else { "" }),
    [string]$GradleExe = "gradle"
)

$ErrorActionPreference = "Stop"

$RootDir = Split-Path -Parent $PSScriptRoot
$AndroidDir = $PSScriptRoot
$JniDir = Join-Path $AndroidDir "rust-jni"
$JniLibsDir = Join-Path $AndroidDir "app\src\main\jniLibs"
$OutDir = Join-Path $RootDir "dist_release"

if (-not $NdkRoot) {
    $NdkParent = Join-Path $SdkRoot "ndk"
    if (Test-Path $NdkParent) {
        $LatestNdk = Get-ChildItem $NdkParent -Directory | Sort-Object Name | Select-Object -Last 1
        if ($LatestNdk) { $NdkRoot = $LatestNdk.FullName }
    }
}

if (-not $NdkRoot -or -not (Test-Path $NdkRoot)) {
    throw "Android NDK not found. Checked SdkRoot=$SdkRoot"
}

$LlvmBin = Join-Path $NdkRoot "toolchains\llvm\prebuilt\windows-x86_64\bin"
if (-not (Test-Path $LlvmBin)) {
    throw "NDK LLVM bin directory missing: $LlvmBin"
}

$env:ANDROID_HOME = $SdkRoot
$env:ANDROID_SDK_ROOT = $SdkRoot
$env:PATH = "$LlvmBin;$env:PATH"

$env:AR_aarch64_linux_android = Join-Path $LlvmBin "llvm-ar.exe"
$env:CC_aarch64_linux_android = Join-Path $LlvmBin "aarch64-linux-android21-clang.cmd"
$env:CXX_aarch64_linux_android = Join-Path $LlvmBin "aarch64-linux-android21-clang++.cmd"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = Join-Path $LlvmBin "aarch64-linux-android21-clang.cmd"

$env:AR_armv7_linux_androideabi = Join-Path $LlvmBin "llvm-ar.exe"
$env:CC_armv7_linux_androideabi = Join-Path $LlvmBin "armv7a-linux-androideabi21-clang.cmd"
$env:CXX_armv7_linux_androideabi = Join-Path $LlvmBin "armv7a-linux-androideabi21-clang++.cmd"
$env:CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER = Join-Path $LlvmBin "armv7a-linux-androideabi21-clang.cmd"

$env:AR_x86_64_linux_android = Join-Path $LlvmBin "llvm-ar.exe"
$env:CC_x86_64_linux_android = Join-Path $LlvmBin "x86_64-linux-android21-clang.cmd"
$env:CXX_x86_64_linux_android = Join-Path $LlvmBin "x86_64-linux-android21-clang++.cmd"
$env:CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER = Join-Path $LlvmBin "x86_64-linux-android21-clang.cmd"

New-Item -ItemType Directory -Force -Path (Join-Path $JniLibsDir "arm64-v8a") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $JniLibsDir "armeabi-v7a") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $JniLibsDir "x86_64") | Out-Null
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Push-Location $JniDir
try {
    foreach ($pair in @(
        @{ Target = "aarch64-linux-android"; Abi = "arm64-v8a" },
        @{ Target = "armv7-linux-androideabi"; Abi = "armeabi-v7a" },
        @{ Target = "x86_64-linux-android"; Abi = "x86_64" }
    )) {
        Write-Output "Building Rust JNI for $($pair.Target) ($($pair.Abi))..."
        cargo build --release --target $pair.Target
        if ($LASTEXITCODE -ne 0) { throw "Cargo build failed for $($pair.Target)" }
        Copy-Item -Force `
            (Join-Path $JniDir "target\$($pair.Target)\release\libmoviebox_android.so") `
            (Join-Path $JniLibsDir "$($pair.Abi)\libmoviebox_android.so")
    }
} finally {
    Pop-Location
}

$ReleaseKeystore = Join-Path $AndroidDir "release.jks"
if (-not $env:MOVIEBOX_KEYSTORE -and -not (Test-Path $ReleaseKeystore)) {
    Write-Output "Generating Android TV release signing keystore..."
    keytool -genkeypair -noprompt -v `
        -keystore $ReleaseKeystore `
        -storepass moviebox `
        -keypass moviebox `
        -alias moviebox `
        -keyalg RSA `
        -keysize 2048 `
        -validity 10000 `
        -dname "CN=MovieBox TV,O=MovieBox,C=IN"
    if ($LASTEXITCODE -ne 0) { throw "keytool keystore generation failed" }
}

Push-Location $AndroidDir
try {
    Write-Output "Building MultiCinema TV & Phone APKs with Gradle..."
    & $GradleExe :app:assembleTvRelease :app:assemblePhoneRelease --no-daemon
    if ($LASTEXITCODE -ne 0) { throw "Gradle assembleRelease failed" }
} finally {
    Pop-Location
}

$TvSrc = Join-Path $AndroidDir "app\build\outputs\apk\tv\release\app-tv-release.apk"
$PhoneSrc = Join-Path $AndroidDir "app\build\outputs\apk\phone\release\app-phone-release.apk"
if (-not (Test-Path $TvSrc)) { throw "TV APK not found at $TvSrc" }
if (-not (Test-Path $PhoneSrc)) { throw "Phone APK not found at $PhoneSrc" }

$TvDest = Join-Path $OutDir "MultiCinema-AndroidTV.apk"
$PhoneDest = Join-Path $OutDir "MultiCinema-Phone.apk"
Copy-Item -Force $TvSrc $TvDest
Copy-Item -Force $PhoneSrc $PhoneDest
Get-Item $TvDest, $PhoneDest | Select-Object Name, Length, FullName
