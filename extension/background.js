// Sends the address of a page or link to `stream`, which opens it in mpv.

const HOST = "stream_tui";
const SITES = [
  "*://*.twitch.tv/*",
  "*://*.youtube.com/*",
  "*://youtu.be/*",
  "*://*.tiktok.com/*",
];

/** Addresses being opened, so a double click does not open two players. */
const opening = new Set();
/** Timers that clear the badge, by tab. */
const clearing = new Map();

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "link",
      title: "Open link in mpv",
      contexts: ["link"],
      targetUrlPatterns: SITES,
    });
    chrome.contextMenus.create({
      id: "page",
      title: "Open in mpv",
      contexts: ["page", "video"],
      documentUrlPatterns: SITES,
    });
  });
});

chrome.action.onClicked.addListener((tab) => openPage(tab));

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === "link") {
    open(info.linkUrl, tab);
  } else {
    openPage(tab);
  }
});

/** The stream moves to mpv, so the page stops playing it. */
async function openPage(tab) {
  if (await open(tab.url, tab)) {
    chrome.scripting
      .executeScript({
        target: { tabId: tab.id },
        func: () => document.querySelectorAll("video").forEach((v) => v.pause()),
      })
      .catch(() => {}); // the tab may be closed by now
  }
}

/** Resolves to whether it is playing. */
async function open(url, tab) {
  if (!url || opening.has(url)) return false;
  opening.add(url);
  badge(tab, "…", "#b58900");
  const error = await send(url);
  opening.delete(url);
  if (error) {
    badge(tab, "!", "#c4314b", 8000);
    chrome.notifications.create({
      type: "basic",
      iconUrl: "icon128.png",
      title: "Not opened in mpv",
      message: error,
    });
    return false;
  }
  badge(tab, "▶", "#2e7d32", 4000);
  return true;
}

/** Resolves once the stream plays, or with a message if it does not. */
function send(url) {
  return new Promise((resolve) => {
    const port = chrome.runtime.connectNative(HOST);
    port.onMessage.addListener((reply) => {
      resolve(reply.error);
      port.disconnect();
    });
    port.onDisconnect.addListener(() => {
      const reason = chrome.runtime.lastError?.message ?? "";
      resolve(
        /not found|forbidden/.test(reason)
          ? "The browser cannot find the stream program. Run: stream extension"
          : `The stream program stopped. ${reason}`,
      );
    });
    port.postMessage({ url });
  });
}

function badge(tab, text, color, clearAfter) {
  if (!tab || tab.id < 0) return;
  const tabId = tab.id;
  const set = (text) => chrome.action.setBadgeText({ tabId, text }).catch(() => {});
  chrome.action.setBadgeBackgroundColor({ tabId, color }).catch(() => {});
  clearTimeout(clearing.get(tabId));
  clearing.delete(tabId);
  set(text);
  if (clearAfter) {
    const clear = () => {
      clearing.delete(tabId);
      set("");
    };
    clearing.set(tabId, setTimeout(clear, clearAfter));
  }
}
