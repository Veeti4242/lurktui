// Sends the address of a page or link to lurktui, which opens it in mpv or adds
// it to the user's list.

const HOST = "lurktui";
const SITES = [
  "*://*.twitch.tv/*",
  "*://*.youtube.com/*",
  "*://youtu.be/*",
  "*://*.tiktok.com/*",
  "*://*.kick.com/*",
];

/** Addresses being opened, so a double click does not open two players. */
const opening = new Set();
/** Timers that clear the badge, by tab. */
const clearing = new Map();

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    const link = { contexts: ["link"], targetUrlPatterns: SITES };
    const page = { contexts: ["page", "video"], documentUrlPatterns: SITES };
    const button = { contexts: ["action"] };
    for (const item of [
      { id: "link", title: "Open link in mpv", ...link },
      { id: "add-link", title: "Add link to my list", ...link },
      { id: "page", title: "Open in mpv", ...page },
      { id: "add-page", title: "Add to my list", ...page },
      { id: "add-button", title: "Add to my list", ...button },
    ]) {
      chrome.contextMenus.create(item);
    }
  });
});

chrome.action.onClicked.addListener((tab) => openPage(tab));

chrome.contextMenus.onClicked.addListener((info, tab) => {
  switch (info.menuItemId) {
    case "link":
      return open(info.linkUrl, tab);
    case "add-link":
      return add(info.linkUrl, tab);
    case "page":
      return openPage(tab);
    default:
      return add(tab.url, tab);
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
  const error = await send({ url });
  opening.delete(url);
  if (error) {
    fail(tab, "Not opened in mpv", error);
    return false;
  }
  badge(tab, "▶", "#2e7d32", 4000);
  return true;
}

/** Twitch channels become favourites, the others are shown under Extras. */
async function add(url, tab) {
  if (!url) return;
  const error = await send({ url, add: true });
  if (error) {
    fail(tab, "Not added to your list", error);
  } else {
    badge(tab, "+", "#2e7d32", 4000);
  }
}

function fail(tab, title, message) {
  badge(tab, "!", "#c4314b", 8000);
  chrome.notifications.create({ type: "basic", iconUrl: "icon128.png", title, message });
}

/** Resolves once it is done, or with a message if it is not. */
function send(request) {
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
    port.postMessage(request);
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
