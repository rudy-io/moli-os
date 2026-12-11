package expo.modules.molialert

import com.google.firebase.messaging.RemoteMessage
import expo.modules.notifications.service.ExpoFirebaseMessagingService

/**
 * Every push of the app comes here first (priority above expo-notifications'
 * own service): an alert from the house opens Moli; anything else, and the
 * token, stay expo-notifications' business.
 */
class AlertMessagingService : ExpoFirebaseMessagingService() {
  override fun onMessageReceived(remoteMessage: RemoteMessage) {
    val data = remoteMessage.data
    if (remoteMessage.notification == null && Alert.isAlert(data)) {
      Alert.show(this, data["title"] ?: "Moli", data["message"] ?: "")
      return
    }
    super.onMessageReceived(remoteMessage)
  }
}
