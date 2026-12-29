plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val syncDesktopUiAssets = tasks.register<Copy>("syncDesktopUiAssets") {
    from(rootProject.file("../desktop/ui"))
    into(layout.projectDirectory.dir("src/main/assets/ui"))
}

tasks.named("preBuild") {
    dependsOn(syncDesktopUiAssets)
}

android {
    namespace = "com.moviebox.tv"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.moviebox.tv"
        minSdk = 21
        targetSdk = 35
        versionCode = 36
        versionName = "0.1.36"

        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
    }

    buildFeatures {
        buildConfig = true
    }

    flavorDimensions += "device"
    productFlavors {
        create("tv") {
            dimension = "device"
            buildConfigField("boolean", "FORCE_TV_MODE", "true")
        }
        create("phone") {
            dimension = "device"
            applicationIdSuffix = ".phone"
            buildConfigField("boolean", "FORCE_TV_MODE", "false")
        }
    }

    signingConfigs {
        create("release") {
            val ksPath = System.getenv("MOVIEBOX_KEYSTORE") ?: "../release.jks"
            val ksFile = file(ksPath)
            if (ksFile.exists()) {
                storeFile = ksFile
                storePassword = System.getenv("MOVIEBOX_KEYSTORE_PASS") ?: "moviebox"
                keyAlias = System.getenv("MOVIEBOX_KEY_ALIAS") ?: "moviebox"
                keyPassword = System.getenv("MOVIEBOX_KEY_PASS") ?: "moviebox"
            } else {
                initWith(getByName("debug"))
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            isShrinkResources = false
            signingConfig = signingConfigs.getByName("release")
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
        debug {
            applicationIdSuffix = ".debug"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.webkit:webkit:1.12.1")
    implementation("androidx.media3:media3-exoplayer:1.5.1")
    implementation("androidx.media3:media3-exoplayer-hls:1.5.1")
    implementation("androidx.media3:media3-exoplayer-dash:1.5.1")
    implementation("androidx.media3:media3-ui:1.5.1")
    implementation("androidx.media3:media3-datasource-okhttp:1.5.1")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
}
