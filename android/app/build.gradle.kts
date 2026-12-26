plugins {
    id("com.android.application")
    id("com.chaquo.python")
}

android {
    namespace = "ing.repo.pawket"
    compileSdk = 34

    defaultConfig {
        applicationId = "ing.repo.pawket"
        minSdk = 29
        targetSdk = 34
        versionCode = 1
        versionName = "0.7.0"
        // Phones from the last ten years, and older 32-bit tablets.
        ndk { abiFilters += listOf("arm64-v8a", "armeabi-v7a") }
        // `-Pemulator` adds the emulators on GitHub's computers.
        if (project.hasProperty("emulator")) ndk { abiFilters += "x86_64" }
    }
    // Runs on a device: `sh android/tests/on_device.sh`.
    defaultConfig { testInstrumentationRunner = "ing.repo.pawket.Check" }
    buildTypes {
        release { isMinifyEnabled = false }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies { testImplementation("junit:junit:4.13.2") }

chaquopy {
    defaultConfig {
        // The newest Python that still runs on 32-bit devices.
        version = "3.11"
        pip { install("yt-dlp==2026.12.12") }
    }
}
