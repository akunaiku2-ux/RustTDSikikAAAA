plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.tgcloud.drive"
    // 37.2, not 37: the Compose 1.14 alphas that main's dependency bump pulled in
    // declare `minCompileSdk 37.2`, and a plain 37 fails `checkDebugAarMetadata`
    // with eight "requires ... compile against version 37.2 or later" errors
    // (run 49116645817).
    //
    // The minor level cannot be written as `compileSdk = 37.2` — that is a Double
    // and AGP wants `Int?`, which reads as "Script compilation error" / "Assignment
    // type mismatch" with no hint that a different form exists (runs 49119322498,
    // 49118741676). AGP 9 expresses it in the block form, and the integer setter is
    // deprecated in 9 and removed in 10.
    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }

    defaultConfig {
        applicationId = "app.tgcloud.drive"
        minSdk = 26
        targetSdk = 37
        // NOT a constant. An in-place update is refused unless the new APK's
        // versionCode is *greater* than the installed one, and this value used to
        // be the literal 1 — so every CI build had build 1, the updater compared
        // 1 <= 1, and refused every update it ever downloaded. The screen said
        // "already up to date" forever, which reads as a dead updater rather than
        // a constant.
        //
        // CI passes the run number. A local build falls back to 1, because a
        // developer's APK only has to install, not to update.
        versionCode = System.getenv("APP_VERSION_CODE")?.trim()?.toIntOrNull() ?: 1
        versionName = System.getenv("APP_VERSION_NAME")?.trim()?.takeIf { it.isNotEmpty() }
            ?: "0.1.0"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        // Telegram API credentials come from the environment at build time —
        // never from the repository (it is public). CI supplies them from
        // repository secrets; a local build without them produces an APK that
        // refuses to contact Telegram and says why (see ApiCredentials.kt).
        //
        // `TG_API_ID` defaults to 0 and `TG_API_HASH` to "" so a build never
        // fails for the *absence* of a credential — it fails honestly at
        // runtime instead, which is testable.
        val tgApiId = System.getenv("TG_API_ID")?.trim()?.toIntOrNull() ?: 0
        val tgApiHash = System.getenv("TG_API_HASH")?.trim() ?: ""
        buildConfigField("int", "TG_API_ID", tgApiId.toString())
        buildConfigField("String", "TG_API_HASH", "\"$tgApiHash\"")
        // Configuration-time proof that the secret reached THIS build, without
        // printing it: `api_hash` is a credential, but its *length* is not.
        // Without this line "did the secret arrive?" can only be inferred, and
        // inference is what the APK size cannot give (the signature block is
        // page-padded, so a 33-byte change leaves the file size identical).
        logger.lifecycle(
            "app: credentials apiId=${if (tgApiId > 0) "set" else "missing"} " +
                "apiHashLength=${tgApiHash.length}"
        )
        // ARM64 ONLY (docs/ARCHITECTURE.md §10). CI apk-verify fails otherwise.
        ndk {
            abiFilters += "arm64-v8a"
        }
    }

    // Release signing is enabled only when the user's keystore is provided via
    // environment variables in the release workflow (docs/SIGNING_SETUP.md).
    val keystoreFile = System.getenv("KEYSTORE_FILE")?.takeIf { it.isNotBlank() }
    signingConfigs {
        create("release") {
            if (keystoreFile != null) {
                storeFile = file(keystoreFile)
                storePassword = System.getenv("KEYSTORE_PASSWORD")
                keyAlias = System.getenv("KEY_ALIAS")
                keyPassword = System.getenv("KEY_PASSWORD")
            }
        }

        // A **separate** config for CI debug builds, from its own variables.
        //
        // It must not share `KEYSTORE_FILE`: that name means "the user's release
        // key", and reusing it would sign release APKs with the CI test key —
        // silently, since both paths only check "is it set". One stable CI key
        // is what makes an update installable over the previous build; it has no
        // business anywhere near a release.
        val ciKeystore = System.getenv("CI_KEYSTORE_FILE")?.takeIf { it.isNotBlank() }
        create("ciDebug") {
            if (ciKeystore != null && file(ciKeystore).exists()) {
                storeFile = file(ciKeystore)
                storePassword = ""
                keyAlias = System.getenv("CI_KEY_ALIAS") ?: "agentkey"
                keyPassword = ""
            }
        }
    }

    buildTypes {
        debug {
            if (keystoreFile != null) {
                signingConfig = signingConfigs.getByName("release")
            } else if (file(System.getenv("CI_KEYSTORE_FILE") ?: "").exists()) {
                // Only when no release key was given: a release build must never
                // be signed with the CI test key, even by accident.
                signingConfig = signingConfigs.getByName("ciDebug")
            }
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            if (keystoreFile != null) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    packaging {
        jniLibs {
            useLegacyPackaging = false
            // Belt-and-braces: strip any non-arm64 .so pulled by third-party AARs.
            excludes += setOf(
                "lib/armeabi-v7a/**",
                "lib/x86/**",
                "lib/x86_64/**"
            )
        }
    }
    lint {
        warningsAsErrors = false
        abortOnError = true
        checkReleaseBuilds = false
    }
    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

dependencies {
    implementation(project(":core-bridge"))

    val composeBom = platform("androidx.compose:compose-bom:2026.09.00")
    implementation(composeBom)
    androidTestImplementation(composeBom)

    implementation("androidx.core:core-ktx:1.19.0")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3:1.6.0-alpha02")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.11.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")

    debugImplementation("androidx.compose.ui:ui-tooling")
    debugImplementation("androidx.compose.ui:ui-test-manifest")

    testImplementation("junit:junit:4.13.2")
}
