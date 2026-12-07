plugins {
    id("com.android.application") version "9.3.1"
}

android {
    namespace = "com.example.mobile"
    compileSdk = 36

    defaultConfig {
        minSdkVersion(24)
        targetSdkVersion(36)
        versionCode = 1
        versionName = "1.0"
    }

    buildFeatures {
        resValues = true
        buildConfig = true
    }

    flavorDimensions += "edition"

    productFlavors {
        create("demo") {
            dimension = "edition"
            applicationId = "com.example.mobile.demo"
            resValue("string", "app_name", "Mobile Demo")
        }
        create("full") {
            dimension = "edition"
            applicationId = "com.example.mobile.full"
            resValue("string", "app_name", "Mobile Full")
        }
    }
}

dependencies {
    implementation(project(":shared"))
}
