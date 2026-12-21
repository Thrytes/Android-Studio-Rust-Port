plugins {
    id("com.android.application")
}

android {
    namespace = "com.example.variants"
    compileSdk = 36
    useLibrary("android.test.runner")
    useLibrary("android.test.base")

    defaultConfig {
        applicationId = "com.example.variants"
        minSdk = 24
        targetSdk = 36
        versionCode = 1
        versionName = "1.0"
        testInstrumentationRunner = "android.test.InstrumentationTestRunner"
    }

    flavorDimensions += "tier"
    productFlavors {
        create("free") {
            dimension = "tier"
            applicationId = "com.example.variants.free"
        }
        create("pro") {
            dimension = "tier"
            applicationId = "com.example.variants.pro"
        }
    }
}
