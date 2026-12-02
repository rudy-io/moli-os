plugins { id("com.android.application") }

android {
    namespace = "org.moli.tv"
    compileSdk = 34
    defaultConfig {
        applicationId = "org.moli.tv"
        minSdk = 33
        targetSdk = 34
        versionCode = 1
        versionName = "0.1"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint { abortOnError = true }
}
