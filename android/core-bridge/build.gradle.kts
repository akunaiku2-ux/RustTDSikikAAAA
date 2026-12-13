plugins {
    id("com.android.library")
}

android {
    namespace = "app.tgcloud.drive.bridge"
    // Stays on 37.0: this module pulls no Compose, so nothing here declares
    // `minCompileSdk 37.2`. Only :app needs the minor level.
    compileSdk = 37

    defaultConfig {
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // Required by the UniFFI-generated cleaner, which is emitted only once the
    // bridge exposes an object type (TaggedSession/`SessionHandle`). Android
    // lint would otherwise fail on `androidx.annotation.RequiresApi`.
    implementation("androidx.annotation:annotation:1.11.0")
    // JNA must come from the **AAR**, not the default JAR. The JAR ships
    // desktop dispatch libraries only (darwin/win32/aix); the AAR ships
    // `lib/arm64-v8a/libjnidispatch.so` plus the Android-specific Java code.
    // Resolving the JAR is what made the first real-device build fail to load
    // `libtg_ffi.so` on the phone (D-039).
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
}
