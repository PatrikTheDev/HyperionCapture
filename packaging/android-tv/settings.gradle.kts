pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        exclusiveContent {
            forRepository { maven("https://jitpack.io") }
            filter { includeModule("com.github.MuntashirAkon", "libadb-android") }
        }
        google()
        mavenCentral()
    }
}
rootProject.name = "hyperion-capture-android-tv"
include(":app")
