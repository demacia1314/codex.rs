# codex.rs 0.9.12

- **Email password reset (Forgot password)**: Added self-service password recovery via email across Windows, Android, and iOS Pocket. Users can open **Forgot password** on the sign-in screen, enter their codex.rs username or bound recovery email, request a single-use 6-digit verification code (valid for 10 minutes, rate-limited with cooldown and 5-attempt lockout), and set a new password. Resetting a password immediately revokes all active device sessions and connections on that account.
- **Required recovery email on registration & self-service email binding**: New Link registrations now require a unique email address. Signed-in users (including existing accounts) can view, bind, or change their recovery email under **Account / Me** on Windows, Android, and iOS Pocket using their current password and a 6-digit email verification code.
- **Encrypted Resend HTTP API delivery & CMS management**: The Link relay server now delivers verification emails over HTTPS via the Resend API. Administrators can configure and toggle Resend settings (API key encrypted at rest with ChaCha20-Poly1305 derived from the server master key, sender `From`, optional `Reply-To`), send test emails, and view or set user email addresses directly in the Link Admin Console.

## Installation

[Download the release](https://ios.codex.rs.demacia1314.icu/downloads/) and verify the files against SHA256SUMS.txt. Windows executables are unsigned. For an offline upgrade, finish tasks, exit codex.rs and select your original executable (0.8.0–0.8.12 or 0.9.0–0.9.11). Install the signed ARM64 APK over the existing app to retain your data. On iPhone and iPad, reopen Pocket to load the updated web app. Once a Windows host is on 0.9.10 or newer, future updates can be triggered remotely from your phone via Link.

[Android component sources](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/android-third-party-source.zip)
