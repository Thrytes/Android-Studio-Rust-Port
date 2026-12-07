plugins {
    id("com.android.application") version "9.3.1"
}

android {
    namespace = "dev.rstudio.fixture"
    compileSdk = 36

    defaultConfig {
        minSdkVersion(24)
        targetSdkVersion(36)
        versionCode = 1
        versionName = "1.0"
    }

    buildFeatures {
        // Flavors override the app label through resValue.
        resValues = true
    }

    flavorDimensions += "edition"

    productFlavors {
        create("free") {
            dimension = "edition"
            applicationId = "dev.rstudio.fixture.free"
            resValue("string", "app_name", "Fixture Free")
        }
        create("pro") {
            dimension = "edition"
            applicationId = "dev.rstudio.fixture.pro"
            resValue("string", "app_name", "Fixture Pro")
        }
    }
}
