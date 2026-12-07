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
        google()
        mavenCentral()
    }
}

rootProject.name = "modules-fixture"

// The application module is `:mobile`, but its folder is
// `products/android-client`. Neither the module name nor the folder is `app`.
include(":mobile")
project(":mobile").projectDir = file("products/android-client")

include(":shared")
