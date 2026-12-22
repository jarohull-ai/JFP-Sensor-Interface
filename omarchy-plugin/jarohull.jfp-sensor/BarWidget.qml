import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui

BarWidget {
  id: root
  moduleName: "jarohull.jfp-sensor"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  // Public state properties (also inspectable with `omarchy agent look plugin --set`).
  property bool popupOpen: false
  property bool sensorRunning: false
  property bool busy: false
  property bool gestureFlash: false
  property string lastGestureLabel: ""
  property string cameraId: ""
  property string detectorName: ""
  property bool handsEnabled: false
  property bool actionsEnabled: false
  property int actionsCount: 0
  property string keyId: ""
  property int bufferedAtoms: 0
  property var recentEvents: []
  property string errorCode: ""

  // Tracks explicit user overrides toggled while the sensor is stopped.
  property bool _hasCustomHands: false
  property bool _desiredHands: true
  property bool _hasCustomActions: false
  property bool _desiredActions: true
  property var _pendingStartArgs: null

  readonly property bool effectiveHands: sensorRunning ? handsEnabled : (_hasCustomHands ? _desiredHands : handsEnabled)
  readonly property bool effectiveActions: sensorRunning ? actionsEnabled : (_hasCustomActions ? _desiredActions : actionsEnabled)

  readonly property var gestureLabels: ({
    "wave": true,
    "cover_lens": true,
    "open_palm": true,
    "closed_fist": true,
    "thumbs_up": true,
    "thumbs_down": true,
    "pointing_up": true,
    "victory": true,
    "finger_gun": true,
    "swipe_left": true,
    "swipe_right": true,
    "move_up": true,
    "move_down": true
  })

  function close() {
    popupOpen = false
  }

  function safePlain(value, maxLen) {
    var limit = maxLen > 0 ? maxLen : 64
    var cleaned = String(value === undefined || value === null ? "" : value)
      .replace(/[\x00-\x1f\x7f<>]/g, "")
      .trim()
    if (cleaned.length > limit) return cleaned.slice(0, limit - 1) + "…"
    return cleaned
  }

  function isGestureLabel(label) {
    return gestureLabels[String(label || "").trim()] === true
  }

  function shortKeyId(raw) {
    var clean = safePlain(raw, 80).replace(/[^0-9a-fA-F]/g, "")
    if (clean.length === 0) return strings.t("value.none")
    if (clean.length <= 12) return clean
    return clean.slice(0, 12) + "…"
  }

  function formatEventTime(tsMs) {
    var n = Number(tsMs)
    if (!isFinite(n) || n <= 0) return strings.t("value.none")
    return new Date(n).toLocaleTimeString(Qt.locale(Commons.I18n.formatLocale), "HH:mm:ss")
  }

  function formatEventSummary(ev) {
    if (!ev) return ""
    var label = safePlain(ev.label, 32)
    var eventName = safePlain(ev.event, 32)
    if (eventName !== "" && eventName !== label) return label + " · " + eventName
    return label
  }

  function configFilePath() {
    var xdg = String(Quickshell.env("XDG_CONFIG_HOME") || "").trim()
    if (xdg !== "") return xdg + "/jfp-sensor/config.toml"
    var home = String(Quickshell.env("HOME") || "").trim()
    if (home !== "") return home + "/.config/jfp-sensor/config.toml"
    return ""
  }

  function triggerGestureFlash(label) {
    var clean = safePlain(label, 32)
    if (clean === "") return
    lastGestureLabel = clean
    gestureFlash = true
    gestureFlashTimer.restart()
  }

  function syncWatchProcess() {
    if (sensorRunning) {
      if (!watchProc.running) watchProc.running = true
    } else if (watchProc.running) {
      watchProc.running = false
    }
  }

  function refreshStatus() {
    if (statusProc.running) return
    statusProc.running = true
  }

  function refreshSense() {
    if (!sensorRunning || senseProc.running) return
    senseProc.running = true
  }

  function applyStatusOutput(rawText) {
    var text = String(rawText || "").trim()
    if (text === "" || text.length > 65536) return
    try {
      var data = JSON.parse(text)
      if (!data || typeof data !== "object") return
      var wasRunning = sensorRunning
      sensorRunning = data.running === true
      cameraId = safePlain(data.camera_id, 48)
      detectorName = safePlain(data.detector, 32)
      handsEnabled = data.hands_enabled === true
      actionsEnabled = data.actions_enabled === true
      actionsCount = Math.max(0, Math.min(999, Number(data.actions_count) || 0))
      keyId = safePlain(data.key_id, 80)
      bufferedAtoms = Math.max(0, Math.min(100000, Number(data.buffered_atoms) || 0))
      errorCode = ""
      if (sensorRunning) {
        _hasCustomHands = false
        _hasCustomActions = false
      } else {
        recentEvents = []
        if (wasRunning) {
          gestureFlash = false
          gestureFlashTimer.stop()
        }
      }
      syncWatchProcess()
      if (sensorRunning && popupOpen) refreshSense()
    } catch (e) {
      errorCode = "statusFailed"
    }
  }

  function applySenseOutput(rawText) {
    var text = String(rawText || "").trim()
    if (text === "" || text.length > 262144) return
    try {
      var items = JSON.parse(text)
      if (!Array.isArray(items)) return
      var next = []
      var start = Math.max(0, items.length - 5)
      for (var i = items.length - 1; i >= start; i--) {
        var atom = items[i]
        if (!atom || typeof atom !== "object") continue
        var payload = atom.payload && atom.payload.data ? atom.payload.data : {}
        var meta = atom.metadata || {}
        var label = safePlain(payload.label || payload.event_label || "", 32)
        if (label === "") continue
        var eventName = safePlain(payload.event || label, 32)
        var conf = Number(meta.confidence)
        if (!isFinite(conf)) conf = 0
        conf = Math.max(0, Math.min(1, conf))
        var tsMs = Date.parse(String(atom.timestamp || ""))
        next.push({
          label: label,
          event: eventName,
          confidence: conf,
          timestampMs: isFinite(tsMs) ? tsMs : 0,
          isGesture: isGestureLabel(label)
        })
      }
      recentEvents = next
    } catch (e) {
      // Ignore transient parse failures while sensor is shutting down.
    }
  }

  function handleWatchLine(rawLine) {
    var line = String(rawLine || "").trim()
    if (line === "" || line.length > 2048) return
    var parts = line.split(/\s+/)
    // `format_atom_text`: "<rfc3339> <camera_id> <label> <event> ..."
    if (parts.length < 3) return
    var label = safePlain(parts[2], 32)
    if (isGestureLabel(label)) {
      triggerGestureFlash(label)
    }
    if (popupOpen && !senseProc.running) {
      senseProc.running = true
    }
  }

  function buildStartArgs(overrideHands, overrideActions) {
    var args = ["jfp-sensor", "start"]
    if (overrideHands === true) args.push("--hands")
    else if (overrideHands === false) args.push("--no-hands")
    if (overrideActions === true) args.push("--actions")
    else if (overrideActions === false) args.push("--no-actions")
    return args
  }

  function startSensor(overrideHands, overrideActions) {
    if (busy || startProc.running || stopProc.running) return
    busy = true
    errorCode = ""
    _pendingStartArgs = null
    startProc.command = buildStartArgs(overrideHands, overrideActions)
    startProc.running = true
  }

  function stopSensor(nextStartArgs) {
    if (busy || stopProc.running || startProc.running) return
    busy = true
    errorCode = ""
    _pendingStartArgs = nextStartArgs || null
    if (watchProc.running) watchProc.running = false
    stopProc.running = true
  }

  function toggleSensor() {
    if (busy) return
    if (sensorRunning) {
      stopSensor(null)
    } else {
      startSensor(
        _hasCustomHands ? _desiredHands : null,
        _hasCustomActions ? _desiredActions : null
      )
    }
  }

  function toggleHands() {
    if (busy) return
    var nextHands = !effectiveHands
    if (sensorRunning) {
      stopSensor(buildStartArgs(nextHands, actionsEnabled))
    } else {
      _hasCustomHands = true
      _desiredHands = nextHands
    }
  }

  function toggleActions() {
    if (busy) return
    var nextActions = !effectiveActions
    if (sensorRunning) {
      stopSensor(buildStartArgs(handsEnabled, nextActions))
    } else {
      _hasCustomActions = true
      _desiredActions = nextActions
    }
  }

  function editConfig() {
    if (initConfigProc.running || editorProc.running) return
    var path = configFilePath()
    if (path === "") {
      errorCode = "editorFailed"
      return
    }
    errorCode = ""
    initConfigProc.running = true
  }

  onPopupOpenChanged: {
    if (popupOpen && root.moduleName !== "preview") {
      refreshStatus()
      if (sensorRunning) refreshSense()
    }
  }

  Component.onCompleted: {
    if (root.moduleName !== "preview") {
      refreshStatus()
    }
  }

  Component.onDestruction: {
    if (watchProc.running) watchProc.running = false
  }

  Commons.Translations {
    id: strings
    directory: Qt.resolvedUrl("i18n")
  }

  Timer {
    id: gestureFlashTimer
    interval: 2000
    repeat: false
    onTriggered: root.gestureFlash = false
  }

  Timer {
    id: popupRefreshTimer
    interval: 2500
    repeat: true
    running: root.popupOpen && root.sensorRunning
    onTriggered: {
      root.refreshStatus()
      root.refreshSense()
    }
  }

  Timer {
    id: recheckTimer
    interval: 400
    repeat: false
    onTriggered: root.refreshStatus()
  }

  Process {
    id: statusProc
    command: ["jfp-sensor", "status", "--json"]
    stdout: StdioCollector {
      onStreamFinished: root.applyStatusOutput(text)
    }
  }

  Process {
    id: senseProc
    command: ["jfp-sensor", "sense", "--seconds", "30", "--format", "json"]
    stdout: StdioCollector {
      onStreamFinished: root.applySenseOutput(text)
    }
  }

  Process {
    id: watchProc
    command: ["jfp-sensor", "watch", "--format", "text"]
    stdout: SplitParser {
      splitMarker: "\n"
      onRead: function(line) {
        root.handleWatchLine(line)
      }
    }
    onExited: function() {
      if (root.sensorRunning && !root.busy) {
        recheckTimer.restart()
      }
    }
  }

  Process {
    id: startProc
    command: ["jfp-sensor", "start"]
    onExited: function(code) {
      root.busy = false
      if (code !== 0) {
        root.errorCode = "startFailed"
      }
      recheckTimer.restart()
    }
  }

  Process {
    id: stopProc
    command: ["jfp-sensor", "stop"]
    onExited: function(code) {
      var nextArgs = root._pendingStartArgs
      root._pendingStartArgs = null
      if (code !== 0) {
        root.busy = false
        root.errorCode = "stopFailed"
        recheckTimer.restart()
        return
      }
      if (nextArgs && nextArgs.length > 0) {
        startProc.command = nextArgs
        startProc.running = true
      } else {
        root.busy = false
        root.sensorRunning = false
        root.gestureFlash = false
        root.recentEvents = []
        recheckTimer.restart()
      }
    }
  }

  Process {
    id: initConfigProc
    command: ["jfp-sensor", "init-config", "--profile", "desk-demo"]
    onExited: function() {
      var path = root.configFilePath()
      if (path === "") {
        root.errorCode = "editorFailed"
        return
      }
      editorProc.command = ["omarchy-launch-editor", path]
      editorProc.running = true
      root.popupOpen = false
    }
  }

  Process {
    id: editorProc
    command: ["omarchy-launch-editor"]
    onExited: function(code) {
      if (code !== 0) root.errorCode = "editorFailed"
    }
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.sensorRunning ? "󰈈" : "󰈉"
    dimmed: !root.sensorRunning && !root.gestureFlash
    active: root.gestureFlash
    activeColor: Commons.Color.accent
    tooltipText: root.gestureFlash && root.lastGestureLabel !== ""
      ? strings.t("tooltip.gesture").arg(root.safePlain(root.lastGestureLabel, 32))
      : (root.sensorRunning
        ? strings.t("tooltip.on").arg(root.cameraId !== "" ? root.cameraId : strings.t("value.none"))
        : strings.t("tooltip.off"))
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) {
        root.toggleSensor()
      } else if (mouseButton === Qt.LeftButton) {
        root.popupOpen = !root.popupOpen
      }
    }
  }

  PopupCard {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    contentWidth: popup.fittedContentWidth(Style.space(320))
    contentHeight: popup.fittedContentHeight(column.implicitHeight)

    Column {
      id: column
      width: parent.width
      spacing: Style.spacing.md

      // Header: title + live ON/OFF status badge
      Item {
        width: parent.width
        height: Math.max(titleLabel.implicitHeight, statusBadge.implicitHeight)

        Row {
          anchors.left: parent.left
          anchors.verticalCenter: parent.verticalCenter
          spacing: Style.spacing.sm

          PlainText {
            text: root.sensorRunning ? "󰈈" : "󰈉"
            color: root.gestureFlash
              ? Commons.Color.accent
              : (root.sensorRunning ? Commons.Color.popups.text : Commons.Color.muted)
            font.family: Style.font.family
            font.pixelSize: Style.font.icon
            anchors.verticalCenter: parent.verticalCenter
            Behavior on color { ColorAnimation { duration: Style.duration(160); easing.type: Easing.OutCubic } }
          }

          PlainText {
            id: titleLabel
            text: strings.t("title")
            color: Commons.Color.popups.text
            font.family: Style.font.family
            font.pixelSize: Style.font.subtitle
            font.bold: true
            anchors.verticalCenter: parent.verticalCenter
          }
        }

        PlainText {
          id: statusBadge
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          text: root.busy
            ? strings.t("status.busy")
            : (root.sensorRunning ? strings.t("status.on") : strings.t("status.off"))
          color: root.busy
            ? Commons.Color.warning
            : (root.sensorRunning ? Commons.Color.accent : Commons.Color.muted)
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          font.bold: true
        }
      }

      PanelSeparator {
        foreground: Commons.Color.popups.text
      }

      // Status summary rows
      Column {
        width: parent.width
        spacing: Style.spacing.xs

        Item {
          width: parent.width
          height: Math.max(camKey.implicitHeight, camVal.implicitHeight)
          PlainText {
            id: camKey
            anchors.left: parent.left
            text: strings.t("field.camera")
            color: Commons.Color.muted
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
          }
          PlainText {
            id: camVal
            anchors.right: parent.right
            text: root.sensorRunning && root.cameraId !== ""
              ? (root.detectorName !== "" ? root.cameraId + " · " + root.detectorName : root.cameraId)
              : strings.t("value.none")
            color: Commons.Color.popups.text
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
            elide: Text.ElideRight
          }
        }

        Item {
          width: parent.width
          height: Math.max(handsKey.implicitHeight, handsVal.implicitHeight)
          PlainText {
            id: handsKey
            anchors.left: parent.left
            text: strings.t("field.hands")
            color: Commons.Color.muted
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
          }
          PlainText {
            id: handsVal
            anchors.right: parent.right
            text: root.effectiveHands ? strings.t("status.on") : strings.t("status.off")
            color: root.effectiveHands ? Commons.Color.accent : Commons.Color.muted
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
          }
        }

        Item {
          width: parent.width
          height: Math.max(actionsKey.implicitHeight, actionsVal.implicitHeight)
          PlainText {
            id: actionsKey
            anchors.left: parent.left
            text: strings.t("field.actions")
            color: Commons.Color.muted
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
          }
          PlainText {
            id: actionsVal
            anchors.right: parent.right
            text: root.effectiveActions
              ? strings.tn("value.actionsOn", root.actionsCount).arg(Commons.I18n.formatNumber(root.actionsCount, 0))
              : strings.t("status.off")
            color: root.effectiveActions ? Commons.Color.accent : Commons.Color.muted
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
          }
        }

        Item {
          width: parent.width
          height: Math.max(keyIdKey.implicitHeight, keyIdVal.implicitHeight)
          PlainText {
            id: keyIdKey
            anchors.left: parent.left
            text: strings.t("field.keyId")
            color: Commons.Color.muted
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
          }
          PlainText {
            id: keyIdVal
            anchors.right: parent.right
            text: root.shortKeyId(root.keyId)
            color: Commons.Color.popups.text
            font.family: Style.font.family
            font.pixelSize: Style.font.bodySmall
          }
        }
      }

      PanelSeparator {
        foreground: Commons.Color.popups.text
      }

      // Recent verified events (last 5 within 30s)
      Column {
        width: parent.width
        spacing: Style.spacing.xs

        PlainText {
          width: parent.width
          text: strings.t("popup.recentEvents")
          color: Commons.Color.muted
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
          font.bold: true
        }

        PlainText {
          visible: root.recentEvents.length === 0
          width: parent.width
          text: root.sensorRunning ? strings.t("popup.noEvents") : strings.t("popup.stoppedHint")
          color: Commons.Color.muted
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
        }

        Repeater {
          model: root.recentEvents
          delegate: Item {
            required property var modelData
            width: column.width
            height: Math.max(evLabel.implicitHeight, evMeta.implicitHeight) + Style.spacing.xxs

            Rectangle {
              id: evDot
              width: Style.space(6)
              height: Style.space(6)
              radius: width / 2
              anchors.left: parent.left
              anchors.verticalCenter: parent.verticalCenter
              color: modelData.isGesture ? Commons.Color.accent : Commons.Color.muted
            }

            PlainText {
              id: evLabel
              anchors.left: evDot.right
              anchors.leftMargin: Style.spacing.sm
              anchors.right: evMeta.left
              anchors.rightMargin: Style.spacing.sm
              anchors.verticalCenter: parent.verticalCenter
              text: root.formatEventSummary(modelData)
              color: modelData.isGesture ? Commons.Color.accent : Commons.Color.popups.text
              font.family: Style.font.family
              font.pixelSize: Style.font.bodySmall
              font.bold: modelData.isGesture
              elide: Text.ElideRight
            }

            PlainText {
              id: evMeta
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              text: strings.t("event.confidence").arg(Commons.I18n.formatNumber(Math.round((Number(modelData.confidence) || 0) * 100), 0))
                + " · " + root.formatEventTime(modelData.timestampMs)
              color: Commons.Color.muted
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
          }
        }
      }

      PanelSeparator {
        foreground: Commons.Color.popups.text
      }

      // Controls
      Column {
        width: parent.width
        spacing: Style.spacing.sm

        Button {
          width: parent.width
          height: Style.spacing.controlHeight
          bordered: true
          selected: root.sensorRunning
          enabled: !root.busy
          iconText: root.sensorRunning ? "󰓛" : "󰐊"
          text: root.sensorRunning ? strings.t("button.stop") : strings.t("button.start")
          onClicked: root.toggleSensor()
        }

        Row {
          width: parent.width
          spacing: Style.spacing.sm

          Button {
            width: Math.floor((parent.width - parent.spacing) / 2)
            height: Style.spacing.controlHeight
            bordered: true
            selected: root.effectiveHands
            enabled: !root.busy
            iconText: "󰹇"
            text: root.effectiveHands ? strings.t("button.handsOn") : strings.t("button.handsOff")
            onClicked: root.toggleHands()
          }

          Button {
            width: Math.ceil((parent.width - parent.spacing) / 2)
            height: Style.spacing.controlHeight
            bordered: true
            selected: root.effectiveActions
            enabled: !root.busy
            iconText: "󱐋"
            text: root.effectiveActions ? strings.t("button.actionsOn") : strings.t("button.actionsOff")
            onClicked: root.toggleActions()
          }
        }

        Button {
          width: parent.width
          height: Style.spacing.controlHeight
          bordered: true
          iconText: "󰒓"
          text: strings.t("button.editConfig")
          onClicked: root.editConfig()
        }
      }

      PlainText {
        visible: root.errorCode !== ""
        width: parent.width
        wrapMode: Text.WordWrap
        text: root.errorCode !== "" ? strings.t("error." + root.errorCode) : ""
        color: Commons.Color.urgent
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
      }
    }
  }
}
