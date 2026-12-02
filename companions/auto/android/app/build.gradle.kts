plugins { id("com.android.application"); id("org.jetbrains.kotlin.android") }
android {
    namespace = "org.moli.auto"
    compileSdk = 34
    defaultConfig { applicationId = "org.moli.auto"; minSdk = 29; targetSdk = 34; versionCode = 1; versionName = "0.1.0" }
    buildFeatures { buildConfig = true }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    kotlinOptions { jvmTarget = "17" }
    sourceSets["main"].assets.srcDirs("../../dist")
    androidResources { noCompress += listOf("glb", "wav") }
}
dependencies { implementation("androidx.webkit:webkit:1.12.1"); testImplementation("junit:junit:4.13.2") }
