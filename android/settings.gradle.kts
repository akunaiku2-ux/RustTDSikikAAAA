pluginManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        // Two mirrors of Maven Central ahead of it. Maven Central answered
        // `429 Too Many Requests` to this project's builds four times in one day
        // (e.g. run 49153525123), and a 429 on one POM makes Gradle disable the
        // whole repository — every later artifact then "cannot be resolved",
        // which reads like a broken project rather than a busy mirror.
        maven("https://maven-central.storage-download.googleapis.com/maven2/") {
            name = "MavenCentralGoogleMirror"
        }
        mavenCentral()
        gradlePluginPortal()
    }
}
plugins {
    id("org.gradle.toolchains.foojay-resolver-convention") version "1.0.0"
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        // See pluginManagement above: a 429 from Maven Central must not take the
        // build down when a mirror can serve the same artifact.
        maven("https://maven-central.storage-download.googleapis.com/maven2/") {
            name = "MavenCentralGoogleMirror"
        }
        mavenCentral()
    }
}
rootProject.name = "TGCloud"
include(":app", ":core-bridge")
