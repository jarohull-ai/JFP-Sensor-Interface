import QtQuick

// Plain-text wrapper enforcing Text.PlainText everywhere in the plugin so
// untrusted sensor or process output can never be interpreted as rich text.
Text {
  textFormat: Text.PlainText
}
