// Masks product names in web content while Stealth Evasion is on. Window titles
// are neutralized natively; this helper covers names that UI Automation clients
// read from the web content: the document title, alt text, tooltips, aria
// labels and static UI text. It also marks the page as aria-hidden so Chromium
// removes the web content from the accessibility tree. User content inside
// [data-preserve-text] (answer markdown) and form fields is not rewritten.

const decode = (codes: number[]): string => String.fromCharCode(...codes);
const productWords = [decode([114, 117, 115, 116, 99, 108, 117, 101, 108, 121]), decode([48, 120, 80, 121, 65, 73])];
const hasProductName = new RegExp(productWords.join('|'), 'i');
const productNamePattern = new RegExp(productWords.join('|'), 'gi');
const neutralName = 'Assistant';
const maskedAttributes = ['alt', 'title', 'aria-label', 'aria-description'] as const;
type MaskedAttribute = (typeof maskedAttributes)[number];
const skipTextSelector =
  '[data-preserve-text], textarea, input, pre, code, script, style, [contenteditable], .katex';

const attributeOriginals = new WeakMap<Element, Map<MaskedAttribute, string>>();
const textOriginals = new WeakMap<Text, string>();
let observer: MutationObserver | null = null;
let hiddenRoots: { element: Element; previous: string | null }[] = [];

function maskElement(element: Element): void {
  for (const attribute of maskedAttributes) {
    const value = element.getAttribute(attribute);
    if (!value || !hasProductName.test(value)) continue;
    let saved = attributeOriginals.get(element);
    if (!saved) {
      saved = new Map();
      attributeOriginals.set(element, saved);
    }
    if (!saved.has(attribute)) saved.set(attribute, value);
    element.setAttribute(attribute, value.replace(productNamePattern, neutralName));
  }
}

function maskTextNode(node: Text): void {
  const value = node.nodeValue;
  if (!value || !hasProductName.test(value)) return;
  const parent = node.parentElement;
  if (parent && parent.closest(skipTextSelector)) return;
  if (!textOriginals.has(node)) textOriginals.set(node, value);
  node.nodeValue = value.replace(productNamePattern, neutralName);
}

function maskNode(root: Node): void {
  if (root instanceof Text) {
    maskTextNode(root);
    return;
  }
  if (!(root instanceof Element) && root.nodeType !== Node.DOCUMENT_NODE) return;
  if (root instanceof Element) maskElement(root);
  const container = root as ParentNode;
  for (const element of container.querySelectorAll('*')) maskElement(element);
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let current = walker.nextNode(); current; current = walker.nextNode()) {
    maskTextNode(current as Text);
  }
}

export function maskProductAttributes(root: ParentNode): void {
  maskNode(root as Node);
}

export function restoreProductAttributes(root: ParentNode): void {
  const elements: Element[] = [];
  if (root instanceof Element) elements.push(root);
  elements.push(...root.querySelectorAll('*'));
  for (const element of elements) {
    const saved = attributeOriginals.get(element);
    if (!saved) continue;
    for (const [attribute, value] of saved) element.setAttribute(attribute, value);
    attributeOriginals.delete(element);
  }
  const walker = document.createTreeWalker(root as Node, NodeFilter.SHOW_TEXT);
  for (let current = walker.nextNode(); current; current = walker.nextNode()) {
    const text = current as Text;
    const original = textOriginals.get(text);
    if (original === undefined) continue;
    text.nodeValue = original;
    textOriginals.delete(text);
  }
}

function hideRoot(element: Element): void {
  if (hiddenRoots.some((entry) => entry.element === element)) return;
  hiddenRoots.push({ element, previous: element.getAttribute('aria-hidden') });
  element.setAttribute('aria-hidden', 'true');
}

function setAriaHidden(enabled: boolean): void {
  if (enabled) {
    if (hiddenRoots.length > 0) return;
    // Chromium keeps the accessibility tree when aria-hidden is only on html
    // or body; the application mount node and every direct body child must
    // carry it too, including portals appended beside #app.
    for (const element of [
      document.documentElement,
      document.body,
      ...Array.from(document.body?.children ?? []),
    ]) {
      if (element) hideRoot(element);
    }
    return;
  }
  for (const { element, previous } of hiddenRoots) {
    if (previous === null) element.removeAttribute('aria-hidden');
    else element.setAttribute('aria-hidden', previous);
  }
  hiddenRoots = [];
}

export function setProductMask(enabled: boolean): void {
  if (typeof document === 'undefined' || typeof MutationObserver === 'undefined') return;
  if (enabled) {
    setAriaHidden(true);
    maskNode(document);
    if (!observer) {
      observer = new MutationObserver((mutations) => {
        for (const mutation of mutations) {
          if (mutation.type === 'attributes' && mutation.target instanceof Element) {
            maskElement(mutation.target);
          } else if (mutation.type === 'characterData' && mutation.target instanceof Text) {
            maskTextNode(mutation.target);
          } else if (mutation.type === 'childList') {
            for (const node of mutation.addedNodes) {
              if (node instanceof Element) {
                if (node.parentElement === document.body) hideRoot(node);
                maskNode(node);
              }
            }
          }
        }
      });
      observer.observe(document.documentElement, {
        subtree: true,
        childList: true,
        characterData: true,
        attributes: true,
        attributeFilter: [...maskedAttributes],
      });
    }
    return;
  }
  observer?.disconnect();
  observer = null;
  setAriaHidden(false);
  restoreProductAttributes(document);
}
