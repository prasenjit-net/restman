//! What scripts can use, written by hand: Postman's own type definitions list
//! what Restman does not support, and lack what comes from its libraries. The
//! tests compare it with the sandbox.
//!
//! The order is the one things are offered in, so what is needed most is first.

/// What a value is, as far as it matters for what can be done with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    /// Nothing is known about it.
    Any,
    Pm,
    Info,
    Environment,
    Globals,
    Collection,
    /// The variables of all scopes.
    Variables,
    /// The row of the data file.
    Row,
    Request,
    Url,
    Query,
    RequestBody,
    RequestHeaders,
    /// The response to the request that the script belongs to.
    Response,
    /// The response to a request that the script has sent.
    Answer,
    ResponseHeaders,
    AnswerHeaders,
    Cookies,
    Jar,
    Execution,
    Location,
    Test,
    ResponseIs,
    ResponseHas,
    ResponseWhich,
    ResponseAnd,
    Expected,
    Assertion,
    Console,
    Json,
    Object,
    Math,
    DateClass,
    Date,
    Crypto,
    Encodings,
    Encoding,
    Digest,
    Promise,
    Text,
    /// The body of the response as text.
    BodyText,
    Number,
    List,
}

/// What a property is, or a function returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gives {
    A(Kind),
    Promised(Kind),
    /// What it was called on.
    Same,
    /// One of the list it was called on.
    Item,
    /// The body of the response, read as JSON.
    Body,
    BodyText,
    HeadersOf,
    /// The text it was given, read as JSON.
    Parsed,
    /// The module of that name.
    Module,
}

/// What the first parameter of a function names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Names {
    Variable,
    Module,
    Request,
    Header,
    Type,
}

/// When something exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Always,
    Before,
    After,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) name: &'static str,
    /// The parameters of a function. Those ending in `?` can be left out.
    pub(super) takes: Option<&'static [&'static str]>,
    pub(super) gives: Gives,
    pub(super) about: &'static str,
    /// What a function has apart from what it returns.
    pub(super) has: Option<Kind>,
    pub(super) names: Option<Names>,
    /// What to write for it, as in [`super::snippets`].
    pub(super) written: Option<&'static str>,
    /// Understood, but not offered since there is something better.
    pub(super) old: bool,
    /// Responses to requests that a script has sent lack it.
    own: bool,
    when: When,
}

impl Member {
    const fn naming(mut self, names: Names) -> Self {
        self.names = Some(names);
        self
    }

    const fn having(mut self, kind: Kind) -> Self {
        self.has = Some(kind);
        self
    }

    const fn written(mut self, text: &'static str) -> Self {
        self.written = Some(text);
        self
    }

    const fn old(mut self) -> Self {
        self.old = true;
        self
    }

    const fn own(mut self) -> Self {
        self.own = true;
        self
    }

    /// Only in pre-request scripts.
    const fn before(mut self) -> Self {
        self.when = When::Before;
        self
    }

    /// Only in tests.
    const fn after(mut self) -> Self {
        self.when = When::After;
        self
    }

    pub(super) fn exists(&self, after: bool) -> bool {
        match self.when {
            When::Always => true,
            When::Before => !after,
            When::After => after,
        }
    }

    pub(super) fn parameters(&self) -> String {
        match self.takes {
            Some(takes) => format!("({})", takes.join(", ")),
            None => String::new(),
        }
    }
}

const fn property(name: &'static str, gives: Gives, about: &'static str) -> Member {
    Member {
        name,
        takes: None,
        gives,
        about,
        has: None,
        names: None,
        written: None,
        old: false,
        own: false,
        when: When::Always,
    }
}

const fn a(name: &'static str, kind: Kind, about: &'static str) -> Member {
    property(name, Gives::A(kind), about)
}

const fn call(
    name: &'static str,
    takes: &'static [&'static str],
    gives: Gives,
    about: &'static str,
) -> Member {
    let mut member = property(name, gives, about);
    member.takes = Some(takes);
    member
}

const ANY: Gives = Gives::A(Kind::Any);
const TEXT_OUT: Gives = Gives::A(Kind::Text);
const NUMBER_OUT: Gives = Gives::A(Kind::Number);
const LIST_OUT: Gives = Gives::A(Kind::List);

pub(super) const GLOBALS: &[Member] = &[
    a(
        "pm",
        Kind::Pm,
        "The request, its response, variables and tests",
    ),
    a("console", Kind::Console, "Writes to the console"),
    a("JSON", Kind::Json, "Reads and writes JSON"),
    call(
        "require",
        &["module"],
        Gives::Module,
        "One of the included libraries",
    )
    .naming(Names::Module),
    a("Object", Kind::Object, "Functions for objects"),
    a("Math", Kind::Math, "Mathematical functions"),
    a(
        "Date",
        Kind::DateClass,
        "Dates and times; new Date() is the current one",
    ),
    call("btoa", &["text"], TEXT_OUT, "Encodes text as Base64"),
    call("atob", &["base64"], TEXT_OUT, "Decodes Base64 to text"),
    call(
        "encodeURIComponent",
        &["text"],
        TEXT_OUT,
        "Encodes text for use in an address",
    ),
    call(
        "decodeURIComponent",
        &["text"],
        TEXT_OUT,
        "Decodes a part of an address",
    ),
    call(
        "parseInt",
        &["text", "base?"],
        NUMBER_OUT,
        "The whole number at the start of a text",
    ),
    call(
        "parseFloat",
        &["text"],
        NUMBER_OUT,
        "The number at the start of a text",
    ),
    call(
        "setTimeout",
        &["run", "milliseconds"],
        NUMBER_OUT,
        "Runs a function later",
    ),
    // The sandbox warns about these when they are used.
    a(
        "responseBody",
        Kind::BodyText,
        "The body as text. Newer: pm.response.text()",
    )
    .old()
    .after(),
    a(
        "CryptoJS",
        Kind::Crypto,
        "Hashes and encryption. Newer: require(\"crypto-js\")",
    )
    .old(),
    a(
        "_",
        Kind::Any,
        "Functions for lists and objects. Newer: require(\"lodash\")",
    )
    .old(),
    call(
        "xml2Json",
        &["text"],
        ANY,
        "XML as an object. Newer: require(\"xml2js\")",
    )
    .old(),
];

const PM: &[Member] = &[
    property("response", Gives::A(Kind::Response), "The response to the request").after(),
    call("test", &["name", "check"], ANY, "Runs a check, which fails if it throws an error")
        .having(Kind::Test)
        .written("test(\"|\", () => {\n\t\n})"),
    call("expect", &["value", "message?"], Gives::A(Kind::Expected), "Starts an assertion about a value"),
    a("environment", Kind::Environment, "The variables of the selected environment"),
    a("collectionVariables", Kind::Collection, "The variables of the collection"),
    a("variables", Kind::Variables, "The variables of all scopes. What is set here lasts for the run"),
    a("globals", Kind::Globals, "The global variables"),
    a("iterationData", Kind::Row, "The current row of the data file"),
    a("request", Kind::Request, "The request the script belongs to"),
    call(
        "sendRequest",
        &["request", "callback?"],
        Gives::Promised(Kind::Answer),
        "Sends another request, given as an address or an object. Without a callback, await the response",
    )
    .written("sendRequest(\"|\", (error, response) => {\n\t\n})"),
    a("cookies", Kind::Cookies, "The cookies for the address of the request"),
    a("execution", Kind::Execution, "Controls what runs next"),
    a("info", Kind::Info, "About this run of the script"),
];

const INFO: &[Member] = &[
    a("requestName", Kind::Text, "The name of the request"),
    a("requestId", Kind::Text, "The id of the request"),
    a(
        "iteration",
        Kind::Number,
        "The number of the iteration, from 0",
    ),
    a(
        "iterationCount",
        Kind::Number,
        "How many iterations there will be",
    ),
    a("eventName", Kind::Text, "prerequest or test"),
];

const SCOPE: &[Member] = &[
    call("get", &["name"], ANY, "The value of a variable").naming(Names::Variable),
    call("set", &["name", "value"], ANY, "Sets a variable").naming(Names::Variable),
    call(
        "has",
        &["name"],
        ANY,
        "Whether there is a variable of this name",
    )
    .naming(Names::Variable),
    call("unset", &["name"], ANY, "Removes a variable").naming(Names::Variable),
    call(
        "replaceIn",
        &["text"],
        TEXT_OUT,
        "Fills in the {{variables}} in a text",
    ),
    call("toObject", &[], ANY, "All variables as an object"),
    call("clear", &[], ANY, "Removes all variables"),
];

const ENVIRONMENT: &[Member] = &[a("name", Kind::Text, "The name of the environment")];

const ROW: &[Member] = &[
    call("get", &["column"], ANY, "The value in a column of the row").naming(Names::Variable),
    call(
        "has",
        &["column"],
        ANY,
        "Whether there is a column of this name",
    )
    .naming(Names::Variable),
    call("toObject", &[], ANY, "The row as an object"),
];

const REQUEST: &[Member] = &[
    a("url", Kind::Url, "The address"),
    a("method", Kind::Text, "The method, such as GET"),
    a("headers", Kind::RequestHeaders, "The headers"),
    a("body", Kind::RequestBody, "The body, if there is one"),
    call(
        "addHeader",
        &["header"],
        ANY,
        "Adds a header, such as { key: \"X-Id\", value: \"1\" }",
    )
    .written("addHeader({ key: \"|\", value: \"\" })"),
    call(
        "upsertHeader",
        &["header"],
        ANY,
        "Adds a header, or replaces the one of that name",
    )
    .written("upsertHeader({ key: \"|\", value: \"\" })"),
    call("removeHeader", &["name"], ANY, "Removes a header"),
    call(
        "addQueryParams",
        &["params"],
        ANY,
        "Adds query parameters, such as \"a=1&b=2\"",
    ),
    call(
        "removeQueryParams",
        &["names"],
        ANY,
        "Removes query parameters",
    ),
    call("toJSON", &[], ANY, "The request as an object"),
];

const URL: &[Member] = &[
    call("toString", &[], TEXT_OUT, "The whole address"),
    call("getHost", &[], TEXT_OUT, "The host"),
    call("getPath", &[], TEXT_OUT, "The path"),
    call("getPathWithQuery", &[], TEXT_OUT, "The path and the query"),
    call("getQueryString", &[], TEXT_OUT, "The query"),
    a("query", Kind::Query, "The query parameters"),
    a("host", Kind::List, "The parts of the host"),
    a("path", Kind::List, "The parts of the path"),
    a("protocol", Kind::Text, "The protocol, such as https"),
    a("port", Kind::Text, "The port, if the address has one"),
    call(
        "addQueryParams",
        &["params"],
        ANY,
        "Adds query parameters, such as \"a=1&b=2\"",
    ),
    call(
        "removeQueryParams",
        &["names"],
        ANY,
        "Removes query parameters",
    ),
    call("update", &["url"], ANY, "Replaces the address"),
];

/// Of lists with names, such as headers.
const ENTRIES: &[Member] = &[
    call(
        "get",
        &["name"],
        TEXT_OUT,
        "The value of the entry with this name",
    )
    .naming(Names::Header),
    call(
        "has",
        &["name"],
        ANY,
        "Whether there is an entry with this name",
    )
    .naming(Names::Header),
    call("toObject", &[], ANY, "The entries as an object"),
    call("all", &[], LIST_OUT, "The entries as a list"),
    call("count", &[], NUMBER_OUT, "How many entries there are"),
    call("each", &["run"], ANY, "Runs a function for each entry"),
];

const CHANGES: &[Member] = &[
    call(
        "add",
        &["entry"],
        ANY,
        "Adds an entry, such as { key: \"X-Id\", value: \"1\" }",
    )
    .written("add({ key: \"|\", value: \"\" })"),
    call(
        "upsert",
        &["entry"],
        ANY,
        "Adds an entry, or replaces the one of that name",
    )
    .written("upsert({ key: \"|\", value: \"\" })"),
    call("remove", &["name"], ANY, "Removes an entry"),
    call("clear", &[], ANY, "Removes all entries"),
];

const REQUEST_BODY: &[Member] = &[
    a("raw", Kind::Text, "The text of a raw body"),
    a("mode", Kind::Text, "What kind of body it is, such as raw"),
    call(
        "update",
        &["body"],
        ANY,
        "Replaces the body, such as { mode: \"raw\", raw: \"…\" }",
    ),
    call("toString", &[], TEXT_OUT, "The body as text"),
    call("isEmpty", &[], ANY, "Whether there is nothing in it"),
];

const RESPONSE: &[Member] = &[
    call("json", &[], Gives::Body, "The body, read as JSON"),
    call("text", &[], Gives::BodyText, "The body as text"),
    a("code", Kind::Number, "The status code, such as 200"),
    a(
        "status",
        Kind::Text,
        "The words after the status code, such as OK",
    ),
    property("headers", Gives::HeadersOf, "The headers"),
    a(
        "responseTime",
        Kind::Number,
        "How long it took, in milliseconds",
    ),
    a(
        "responseSize",
        Kind::Number,
        "The size of the body, in bytes",
    )
    .own(),
    a(
        "to",
        Kind::ResponseWhich,
        "Starts an assertion about the response",
    )
    .own(),
    call(
        "reason",
        &[],
        TEXT_OUT,
        "The words after the status code, such as OK",
    ),
    call("size", &[], ANY, "The sizes of body and headers, in bytes"),
    call("dataURI", &[], TEXT_OUT, "The body as a data: address"),
];

const COOKIES: &[Member] = &[
    call("get", &["name"], TEXT_OUT, "The value of a cookie"),
    call(
        "has",
        &["name"],
        ANY,
        "Whether there is a cookie of this name",
    ),
    call("toObject", &[], ANY, "The cookies as an object"),
    call(
        "jar",
        &[],
        Gives::A(Kind::Jar),
        "The cookies of all addresses",
    ),
];

const JAR: &[Member] = &[
    call(
        "get",
        &["url", "name", "callback?"],
        Gives::Promised(Kind::Text),
        "The value of a cookie",
    ),
    call(
        "getAll",
        &["url", "callback?"],
        Gives::Promised(Kind::List),
        "All cookies for an address",
    ),
    call(
        "set",
        &["url", "name", "value", "callback?"],
        Gives::Promised(Kind::Any),
        "Sets a cookie",
    ),
    call(
        "unset",
        &["url", "name", "callback?"],
        Gives::Promised(Kind::Any),
        "Removes a cookie",
    ),
    call(
        "clear",
        &["url", "callback?"],
        Gives::Promised(Kind::Any),
        "Removes all cookies for an address",
    ),
];

const EXECUTION: &[Member] = &[
    call(
        "setNextRequest",
        &["name"],
        ANY,
        "The request to go on with in a run. null ends the run",
    )
    .naming(Names::Request),
    call(
        "skipRequest",
        &[],
        ANY,
        "Does not send the request, and skips the rest of its scripts",
    )
    .before(),
    a(
        "location",
        Kind::Location,
        "The names from the collection down to the request",
    ),
];

const LOCATION: &[Member] = &[a(
    "current",
    Kind::Text,
    "The name of the collection, folder or request the script belongs to",
)];

const TEST: &[Member] = &[
    call(
        "skip",
        &["name", "check"],
        ANY,
        "Lists a test without running it",
    )
    .written("skip(\"|\", () => {\n\t\n})"),
    call("index", &[], NUMBER_OUT, "How many tests there were so far"),
];

const RESPONSE_WHICH: &[Member] = &[
    a(
        "have",
        Kind::ResponseHas,
        "Goes on to what the response has",
    ),
    a("be", Kind::ResponseIs, "Goes on to what the response is"),
    a("not", Kind::ResponseWhich, "Expects the opposite"),
];

const RESPONSE_HAS: &[Member] = &[
    call(
        "status",
        &["code"],
        Gives::A(Kind::ResponseAnd),
        "Has this status, such as 200 or \"OK\"",
    ),
    call(
        "header",
        &["name", "value?"],
        Gives::A(Kind::ResponseAnd),
        "Has this header",
    )
    .naming(Names::Header),
    call(
        "jsonBody",
        &["path?", "value?"],
        Gives::A(Kind::ResponseAnd),
        "Has a JSON body, or this in it, such as \"user.id\"",
    ),
    call(
        "jsonSchema",
        &["schema"],
        Gives::A(Kind::ResponseAnd),
        "Has a body that fits a JSON Schema",
    ),
    call(
        "body",
        &["text?"],
        Gives::A(Kind::ResponseAnd),
        "Has a body, or exactly this one",
    ),
];

const RESPONSE_IS: &[Member] = &[
    a("ok", Kind::ResponseAnd, "Has status 200"),
    a("success", Kind::ResponseAnd, "Has a status from 200 to 299"),
    a("json", Kind::ResponseAnd, "Has a JSON body"),
    a("error", Kind::ResponseAnd, "Has a status from 400 to 599"),
    a(
        "clientError",
        Kind::ResponseAnd,
        "Has a status from 400 to 499",
    ),
    a(
        "serverError",
        Kind::ResponseAnd,
        "Has a status from 500 to 599",
    ),
    a(
        "redirection",
        Kind::ResponseAnd,
        "Has a status from 300 to 399",
    ),
    a("accepted", Kind::ResponseAnd, "Has status 202"),
    a("badRequest", Kind::ResponseAnd, "Has status 400"),
    a("unauthorized", Kind::ResponseAnd, "Has status 401"),
    a("forbidden", Kind::ResponseAnd, "Has status 403"),
    a("notFound", Kind::ResponseAnd, "Has status 404"),
    a("rateLimited", Kind::ResponseAnd, "Has status 429"),
];

const RESPONSE_AND: &[Member] = &[a(
    "and",
    Kind::ResponseWhich,
    "Goes on with another assertion",
)];

const EXPECTED: &[Member] = &[
    a("to", Kind::Assertion, "Goes on to what is expected"),
    a("not", Kind::Assertion, "Expects the opposite"),
];

const ON: Gives = Gives::A(Kind::Assertion);

const ASSERTION: &[Member] = &[
    a("be", Kind::Assertion, "Only makes it easier to read"),
    a("have", Kind::Assertion, "Only makes it easier to read"),
    a("not", Kind::Assertion, "Expects the opposite"),
    call(
        "eql",
        &["value"],
        ON,
        "Equals a value, comparing objects and lists by what is in them",
    ),
    call("equal", &["value"], ON, "Is the same value (===)"),
    call(
        "include",
        &["value"],
        ON,
        "Contains a text, an item or properties",
    )
    .having(Kind::Assertion),
    call("a", &["type"], ON, "Is of a type, such as \"string\"")
        .naming(Names::Type)
        .having(Kind::Assertion),
    call("an", &["type"], ON, "Is of a type, such as \"array\"")
        .naming(Names::Type)
        .having(Kind::Assertion),
    call(
        "property",
        &["name", "value?"],
        ON,
        "Has a property. Goes on with its value",
    ),
    call("lengthOf", &["number"], ON, "Has this length").having(Kind::Assertion),
    call("above", &["number"], ON, "Is more than a number"),
    call("below", &["number"], ON, "Is less than a number"),
    call("least", &["number"], ON, "Is a number or more"),
    call("most", &["number"], ON, "Is a number or less"),
    call(
        "within",
        &["from", "to"],
        ON,
        "Is in a range, including its ends",
    ),
    call(
        "closeTo",
        &["number", "difference"],
        ON,
        "Is about a number",
    ),
    a("true", Kind::Assertion, "Is true"),
    a("false", Kind::Assertion, "Is false"),
    a("null", Kind::Assertion, "Is null"),
    a("undefined", Kind::Assertion, "Is undefined"),
    a("exist", Kind::Assertion, "Is neither null nor undefined"),
    a("ok", Kind::Assertion, "Counts as true"),
    a("empty", Kind::Assertion, "Has nothing in it"),
    a(
        "deep",
        Kind::Assertion,
        "Compares objects and lists by what is in them",
    ),
    a(
        "nested",
        Kind::Assertion,
        "Takes paths for names, such as \"user.id\"",
    ),
    a("any", Kind::Assertion, "Wants one of the keys that follow"),
    a("all", Kind::Assertion, "Wants all of the keys that follow"),
    call(
        "keys",
        &["...names"],
        ON,
        "Has these properties and no others",
    ),
    call("members", &["list"], ON, "Has these items in any order"),
    call("oneOf", &["list"], ON, "Is one of these"),
    call("match", &["pattern"], ON, "Fits a regular expression"),
    call("string", &["text"], ON, "Contains a text"),
    call("satisfy", &["check"], ON, "Makes a function return true"),
    call(
        "throw",
        &["error?"],
        ON,
        "Is a function that throws an error",
    ),
    call("instanceof", &["class"], ON, "Was made by a class"),
    a("and", Kind::Assertion, "Goes on with another assertion"),
    a("that", Kind::Assertion, "Only makes it easier to read"),
    a("which", Kind::Assertion, "Only makes it easier to read"),
    a("with", Kind::Assertion, "Only makes it easier to read"),
    a("to", Kind::Assertion, "Only makes it easier to read"),
];

const CONSOLE: &[Member] = &[
    call("log", &["...values"], ANY, "Writes to the console"),
    call("info", &["...values"], ANY, "Writes to the console"),
    call("warn", &["...values"], ANY, "Writes a warning"),
    call("error", &["...values"], ANY, "Writes an error"),
    call("debug", &["...values"], ANY, "Writes to the console"),
];

const JSON: &[Member] = &[
    call("parse", &["text"], Gives::Parsed, "Reads JSON"),
    call(
        "stringify",
        &["value", "replacer?", "indent?"],
        TEXT_OUT,
        "Writes JSON",
    ),
];

const OBJECT: &[Member] = &[
    call("keys", &["object"], LIST_OUT, "The names of the properties"),
    call(
        "values",
        &["object"],
        LIST_OUT,
        "The values of the properties",
    ),
    call("entries", &["object"], LIST_OUT, "Pairs of name and value"),
    call(
        "assign",
        &["target", "...sources"],
        ANY,
        "Copies properties to another object",
    ),
    call(
        "fromEntries",
        &["pairs"],
        ANY,
        "An object from pairs of name and value",
    ),
];

const MATH: &[Member] = &[
    call("random", &[], NUMBER_OUT, "A random number from 0 up to 1"),
    call("floor", &["number"], NUMBER_OUT, "Rounds down"),
    call("ceil", &["number"], NUMBER_OUT, "Rounds up"),
    call(
        "round",
        &["number"],
        NUMBER_OUT,
        "Rounds to the nearest whole number",
    ),
    call("trunc", &["number"], NUMBER_OUT, "Drops the fraction"),
    call("abs", &["number"], NUMBER_OUT, "Drops the sign"),
    call(
        "min",
        &["...numbers"],
        NUMBER_OUT,
        "The least of some numbers",
    ),
    call(
        "max",
        &["...numbers"],
        NUMBER_OUT,
        "The greatest of some numbers",
    ),
];

const DATE_CLASS: &[Member] = &[
    call("now", &[], NUMBER_OUT, "Milliseconds since 1970"),
    call(
        "parse",
        &["text"],
        NUMBER_OUT,
        "Reads a date, as milliseconds since 1970",
    ),
];

const DATE: &[Member] = &[
    call(
        "toISOString",
        &[],
        TEXT_OUT,
        "Such as 2026-01-31T12:00:00.000Z",
    ),
    call("getTime", &[], NUMBER_OUT, "Milliseconds since 1970"),
    call(
        "toUTCString",
        &[],
        TEXT_OUT,
        "Such as Sat, 31 Jan 2026 12:00:00 GMT",
    ),
    call("getFullYear", &[], NUMBER_OUT, "The year"),
    call("getMonth", &[], NUMBER_OUT, "The month, from 0 for January"),
    call("getDate", &[], NUMBER_OUT, "The day of the month"),
    call(
        "getDay",
        &[],
        NUMBER_OUT,
        "The day of the week, from 0 for Sunday",
    ),
    call("getHours", &[], NUMBER_OUT, "The hour"),
    call("getMinutes", &[], NUMBER_OUT, "The minute"),
    call("getSeconds", &[], NUMBER_OUT, "The second"),
    call(
        "setDate",
        &["day"],
        NUMBER_OUT,
        "Changes the day of the month",
    ),
    call("setHours", &["hour"], NUMBER_OUT, "Changes the hour"),
    call("setMinutes", &["minute"], NUMBER_OUT, "Changes the minute"),
];

const HASH: Gives = Gives::A(Kind::Digest);

const CRYPTO: &[Member] = &[
    call(
        "HmacSHA256",
        &["text", "secret"],
        HASH,
        "Signs with HMAC and SHA-256",
    ),
    call("SHA256", &["text"], HASH, "The SHA-256 hash"),
    call("MD5", &["text"], HASH, "The MD5 hash"),
    call("SHA1", &["text"], HASH, "The SHA-1 hash"),
    call("SHA512", &["text"], HASH, "The SHA-512 hash"),
    call(
        "HmacSHA1",
        &["text", "secret"],
        HASH,
        "Signs with HMAC and SHA-1",
    ),
    call(
        "HmacSHA512",
        &["text", "secret"],
        HASH,
        "Signs with HMAC and SHA-512",
    ),
    a("enc", Kind::Encodings, "Ways to write bytes as text"),
    a("AES", Kind::Any, "Encryption with AES"),
];

const ENCODINGS: &[Member] = &[
    a("Hex", Kind::Encoding, "Hexadecimal digits"),
    a("Base64", Kind::Encoding, "Base64"),
    a("Utf8", Kind::Encoding, "Text in UTF-8"),
];

const ENCODING: &[Member] = &[
    call("parse", &["text"], HASH, "Reads bytes from text"),
    call("stringify", &["bytes"], TEXT_OUT, "Writes bytes as text"),
];

const DIGEST: &[Member] = &[call(
    "toString",
    &["encoding?"],
    TEXT_OUT,
    "The bytes as hexadecimal digits, or in another encoding such as enc.Base64",
)];

const PROMISE: &[Member] = &[
    call("then", &["run"], ANY, "Runs a function with the result"),
    call(
        "catch",
        &["run"],
        ANY,
        "Runs a function with the error, if there is one",
    ),
    call("finally", &["run"], ANY, "Runs a function in any case"),
];

const TEXT: &[Member] = &[
    a("length", Kind::Number, "How long it is"),
    call("includes", &["text"], ANY, "Whether it contains a text"),
    call(
        "startsWith",
        &["text"],
        ANY,
        "Whether it starts with a text",
    ),
    call("endsWith", &["text"], ANY, "Whether it ends with a text"),
    call("split", &["separator"], LIST_OUT, "Its parts as a list"),
    call(
        "replace",
        &["pattern", "text"],
        TEXT_OUT,
        "Replaces the first match",
    ),
    call(
        "replaceAll",
        &["pattern", "text"],
        TEXT_OUT,
        "Replaces all matches",
    ),
    call(
        "match",
        &["pattern"],
        LIST_OUT,
        "What fits a regular expression, or null",
    ),
    call("trim", &[], TEXT_OUT, "Without spaces around it"),
    call("toLowerCase", &[], TEXT_OUT, "In lower case"),
    call("toUpperCase", &[], TEXT_OUT, "In upper case"),
    call("slice", &["from", "to?"], TEXT_OUT, "A part of it"),
    call("substring", &["from", "to?"], TEXT_OUT, "A part of it"),
    call(
        "indexOf",
        &["text"],
        NUMBER_OUT,
        "Where a text is in it, or -1",
    ),
    call(
        "padStart",
        &["length", "fill?"],
        TEXT_OUT,
        "Filled up at the start",
    ),
    call(
        "padEnd",
        &["length", "fill?"],
        TEXT_OUT,
        "Filled up at the end",
    ),
    call("repeat", &["times"], TEXT_OUT, "Several times in a row"),
];

const NUMBER: &[Member] = &[
    call(
        "toFixed",
        &["digits?"],
        TEXT_OUT,
        "With this many digits after the point",
    ),
    call("toString", &["base?"], TEXT_OUT, "As text"),
];

const LIST: &[Member] = &[
    a("length", Kind::Number, "How many items there are"),
    call("forEach", &["run"], ANY, "Runs a function for each item"),
    call(
        "map",
        &["change"],
        LIST_OUT,
        "What a function makes of the items",
    ),
    call(
        "filter",
        &["check"],
        Gives::Same,
        "The items that pass a check",
    ),
    call(
        "find",
        &["check"],
        Gives::Item,
        "The first item that passes a check",
    ),
    call(
        "findIndex",
        &["check"],
        NUMBER_OUT,
        "Where the first item is that passes a check, or -1",
    ),
    call("some", &["check"], ANY, "Whether any item passes a check"),
    call("every", &["check"], ANY, "Whether all items pass a check"),
    call("includes", &["item"], ANY, "Whether an item is in the list"),
    call("indexOf", &["item"], NUMBER_OUT, "Where an item is, or -1"),
    call("join", &["separator?"], TEXT_OUT, "The items as one text"),
    call(
        "reduce",
        &["combine", "start?"],
        ANY,
        "Combines the items to one value",
    ),
    call(
        "slice",
        &["from?", "to?"],
        Gives::Same,
        "A part of the list",
    ),
    call(
        "sort",
        &["compare?"],
        Gives::Same,
        "Puts the items in order",
    ),
    call(
        "reverse",
        &[],
        Gives::Same,
        "Puts the items in reverse order",
    ),
    call(
        "concat",
        &["...lists"],
        LIST_OUT,
        "Together with other lists",
    ),
    call(
        "flatMap",
        &["change"],
        LIST_OUT,
        "The items of the lists that a function returns",
    ),
    call("push", &["...items"], NUMBER_OUT, "Adds items at the end"),
    call("pop", &[], Gives::Item, "Takes the last item out"),
    call("shift", &[], Gives::Item, "Takes the first item out"),
];

/// What a value of some kind has.
pub(super) fn members(kind: Kind) -> impl Iterator<Item = &'static Member> {
    let (first, second): (&[Member], &[Member]) = match kind {
        Kind::Any => (&[], &[]),
        Kind::Pm => (PM, &[]),
        Kind::Info => (INFO, &[]),
        Kind::Environment => (SCOPE, ENVIRONMENT),
        Kind::Globals | Kind::Collection | Kind::Variables => (SCOPE, &[]),
        Kind::Row => (ROW, &[]),
        Kind::Request => (REQUEST, &[]),
        Kind::Url => (URL, &[]),
        Kind::Query | Kind::RequestHeaders => (ENTRIES, CHANGES),
        Kind::RequestBody => (REQUEST_BODY, &[]),
        Kind::Response | Kind::Answer => (RESPONSE, &[]),
        Kind::ResponseHeaders | Kind::AnswerHeaders => (ENTRIES, &[]),
        Kind::Cookies => (COOKIES, &[]),
        Kind::Jar => (JAR, &[]),
        Kind::Execution => (EXECUTION, &[]),
        Kind::Location => (LOCATION, LIST),
        Kind::Test => (TEST, &[]),
        Kind::ResponseIs => (RESPONSE_IS, &[]),
        Kind::ResponseHas => (RESPONSE_HAS, &[]),
        Kind::ResponseWhich => (RESPONSE_WHICH, &[]),
        Kind::ResponseAnd => (RESPONSE_AND, &[]),
        Kind::Expected => (EXPECTED, &[]),
        Kind::Assertion => (ASSERTION, &[]),
        Kind::Console => (CONSOLE, &[]),
        Kind::Json => (JSON, &[]),
        Kind::Object => (OBJECT, &[]),
        Kind::Math => (MATH, &[]),
        Kind::DateClass => (DATE_CLASS, &[]),
        Kind::Date => (DATE, &[]),
        Kind::Crypto => (CRYPTO, &[]),
        Kind::Encodings => (ENCODINGS, &[]),
        Kind::Encoding => (ENCODING, &[]),
        Kind::Digest => (DIGEST, &[]),
        Kind::Promise => (PROMISE, &[]),
        Kind::Text | Kind::BodyText => (TEXT, &[]),
        Kind::Number => (NUMBER, &[]),
        Kind::List => (LIST, &[]),
    };
    let lacks = move |member: &&Member| kind == Kind::Answer && member.own;
    first
        .iter()
        .chain(second)
        .filter(move |member| !lacks(member))
}

pub(super) const MODULES: &[(&str, &str)] = &[
    ("lodash", "Functions for lists and objects"),
    ("moment", "Dates and times"),
    ("crypto-js", "Hashes, signatures and encryption"),
    ("uuid", "Random ids"),
    ("ajv", "Checks JSON against a schema"),
    ("xml2js", "Reads XML"),
    ("cheerio", "Reads HTML"),
    ("csv-parse/lib/sync", "Reads CSV"),
    ("chai", "Assertions"),
    (
        "postman-collection",
        "Requests, headers and the like as objects",
    ),
    ("tv4", "Checks JSON against a schema"),
    ("assert", "Assertions"),
    ("buffer", "Bytes"),
    ("events", "Events"),
    ("path", "Paths of files"),
    ("punycode", "International domain names"),
    ("querystring", "Reads and writes queries"),
    ("stream", "Streams"),
    ("string_decoder", "Text from bytes"),
    ("timers", "Timers"),
    ("url", "Reads and writes addresses"),
    ("util", "Various helpers"),
];

/// What the `typeof` of Chai's `a` and `an` can be.
pub(super) const TYPES: &[&str] = &[
    "string",
    "number",
    "object",
    "array",
    "boolean",
    "null",
    "undefined",
    "function",
];
