plugins {
    id("com.android.library")
}

android {
    namespace = "app.tgcloud.drive.bridge"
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
    implementation("androidx.annotation:annotation:1.9.1")
    implementation("net.java.dev.jna:jna:5.19.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
}
