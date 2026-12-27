// GitHub App installation inventory shared by Settings and monitoring.
// Exhaustion is not inferred when the bounded pagination limit is reached.
const INSTALL_PAGE_LIMIT = 10;
const ACCOUNT_NAME = /^[a-zA-Z0-9_.-]{1,100}$/;
const validAccountName = name => typeof name === "string" &&
  ACCOUNT_NAME.test(name) && name !== "." && name !== "..";

export async function listAvailableInstallations(get) {
  const result = [];
  const seenIds = new Map();
  const seenOwners = new Map();
  let expectedCount = null;
  let countConsistent = true;
  for (let page = 1; page <= INSTALL_PAGE_LIMIT; page++) {
    const response = await get("/user/installations?per_page=100&page=" + page);
    if (!Array.isArray(response?.installations) ||
        response.installations.length > 100) throw Error("Invalid installations response");
    const count = response.total_count;
    if (!Number.isSafeInteger(count) || count < 0 ||
        (expectedCount !== null && expectedCount !== count)) {
      countConsistent = false;
    } else {
      expectedCount = count;
    }
    for (const item of response.installations) {
      const name = item?.account?.login;
      if (!validAccountName(name) ||
          !Number.isSafeInteger(item?.id) || item.id <= 0)
        throw Error("Invalid installations response");
      const identity = name.toLowerCase();
      if (seenIds.has(item.id) || seenOwners.has(identity)) {
        // Identical page-overlap is safe to deduplicate; conflicting
        // account identity cannot authorize a shortened inventory.
        if (seenIds.get(item.id) !== identity ||
            seenOwners.get(identity) !== item.id)
          throw Error("Conflicting installations response");
        continue;
      }
      seenIds.set(item.id, identity);
      seenOwners.set(identity, item.id);
      result.push({ name, id: item.id });
    }
    if (response.installations.length < 100)
      return { items: result, complete: countConsistent && result.length === expectedCount };
  }
  return { items: result, complete: false };
}

