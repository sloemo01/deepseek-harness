//! Exact type-to-extension data from the TypeScript `mime@4.1.1` standard and
//! other tables, preserving that package's first-extension preference and
//! star-removal/all-extension membership semantics.

pub(crate) struct MimeExtensions {
    pub(crate) preferred: &'static str,
    pub(crate) all: &'static [&'static str],
}

pub(crate) static MIME_EXTENSIONS: &[(&str, MimeExtensions)] = &[
    (
        "application/andrew-inset",
        MimeExtensions {
            preferred: "ez",
            all: &["ez"],
        },
    ),
    (
        "application/appinstaller",
        MimeExtensions {
            preferred: "appinstaller",
            all: &["appinstaller"],
        },
    ),
    (
        "application/applixware",
        MimeExtensions {
            preferred: "aw",
            all: &["aw"],
        },
    ),
    (
        "application/appx",
        MimeExtensions {
            preferred: "appx",
            all: &["appx"],
        },
    ),
    (
        "application/appxbundle",
        MimeExtensions {
            preferred: "appxbundle",
            all: &["appxbundle"],
        },
    ),
    (
        "application/atom+xml",
        MimeExtensions {
            preferred: "atom",
            all: &["atom"],
        },
    ),
    (
        "application/atomcat+xml",
        MimeExtensions {
            preferred: "atomcat",
            all: &["atomcat"],
        },
    ),
    (
        "application/atomdeleted+xml",
        MimeExtensions {
            preferred: "atomdeleted",
            all: &["atomdeleted"],
        },
    ),
    (
        "application/atomsvc+xml",
        MimeExtensions {
            preferred: "atomsvc",
            all: &["atomsvc"],
        },
    ),
    (
        "application/atsc-dwd+xml",
        MimeExtensions {
            preferred: "dwd",
            all: &["dwd"],
        },
    ),
    (
        "application/atsc-held+xml",
        MimeExtensions {
            preferred: "held",
            all: &["held"],
        },
    ),
    (
        "application/atsc-rsat+xml",
        MimeExtensions {
            preferred: "rsat",
            all: &["rsat"],
        },
    ),
    (
        "application/automationml-aml+xml",
        MimeExtensions {
            preferred: "aml",
            all: &["aml"],
        },
    ),
    (
        "application/automationml-amlx+zip",
        MimeExtensions {
            preferred: "amlx",
            all: &["amlx"],
        },
    ),
    (
        "application/bdoc",
        MimeExtensions {
            preferred: "bdoc",
            all: &["bdoc"],
        },
    ),
    (
        "application/calendar+xml",
        MimeExtensions {
            preferred: "xcs",
            all: &["xcs"],
        },
    ),
    (
        "application/ccxml+xml",
        MimeExtensions {
            preferred: "ccxml",
            all: &["ccxml"],
        },
    ),
    (
        "application/cdfx+xml",
        MimeExtensions {
            preferred: "cdfx",
            all: &["cdfx"],
        },
    ),
    (
        "application/cdmi-capability",
        MimeExtensions {
            preferred: "cdmia",
            all: &["cdmia"],
        },
    ),
    (
        "application/cdmi-container",
        MimeExtensions {
            preferred: "cdmic",
            all: &["cdmic"],
        },
    ),
    (
        "application/cdmi-domain",
        MimeExtensions {
            preferred: "cdmid",
            all: &["cdmid"],
        },
    ),
    (
        "application/cdmi-object",
        MimeExtensions {
            preferred: "cdmio",
            all: &["cdmio"],
        },
    ),
    (
        "application/cdmi-queue",
        MimeExtensions {
            preferred: "cdmiq",
            all: &["cdmiq"],
        },
    ),
    (
        "application/cpl+xml",
        MimeExtensions {
            preferred: "cpl",
            all: &["cpl"],
        },
    ),
    (
        "application/cu-seeme",
        MimeExtensions {
            preferred: "cu",
            all: &["cu"],
        },
    ),
    (
        "application/cwl",
        MimeExtensions {
            preferred: "cwl",
            all: &["cwl"],
        },
    ),
    (
        "application/dash+xml",
        MimeExtensions {
            preferred: "mpd",
            all: &["mpd"],
        },
    ),
    (
        "application/dash-patch+xml",
        MimeExtensions {
            preferred: "mpp",
            all: &["mpp"],
        },
    ),
    (
        "application/davmount+xml",
        MimeExtensions {
            preferred: "davmount",
            all: &["davmount"],
        },
    ),
    (
        "application/dicom",
        MimeExtensions {
            preferred: "dcm",
            all: &["dcm"],
        },
    ),
    (
        "application/docbook+xml",
        MimeExtensions {
            preferred: "dbk",
            all: &["dbk"],
        },
    ),
    (
        "application/dssc+der",
        MimeExtensions {
            preferred: "dssc",
            all: &["dssc"],
        },
    ),
    (
        "application/dssc+xml",
        MimeExtensions {
            preferred: "xdssc",
            all: &["xdssc"],
        },
    ),
    (
        "application/ecmascript",
        MimeExtensions {
            preferred: "ecma",
            all: &["ecma"],
        },
    ),
    (
        "application/emma+xml",
        MimeExtensions {
            preferred: "emma",
            all: &["emma"],
        },
    ),
    (
        "application/emotionml+xml",
        MimeExtensions {
            preferred: "emotionml",
            all: &["emotionml"],
        },
    ),
    (
        "application/epub+zip",
        MimeExtensions {
            preferred: "epub",
            all: &["epub"],
        },
    ),
    (
        "application/exi",
        MimeExtensions {
            preferred: "exi",
            all: &["exi"],
        },
    ),
    (
        "application/express",
        MimeExtensions {
            preferred: "exp",
            all: &["exp"],
        },
    ),
    (
        "application/fdf",
        MimeExtensions {
            preferred: "fdf",
            all: &["fdf"],
        },
    ),
    (
        "application/fdt+xml",
        MimeExtensions {
            preferred: "fdt",
            all: &["fdt"],
        },
    ),
    (
        "application/font-tdpfr",
        MimeExtensions {
            preferred: "pfr",
            all: &["pfr"],
        },
    ),
    (
        "application/geo+json",
        MimeExtensions {
            preferred: "geojson",
            all: &["geojson"],
        },
    ),
    (
        "application/gml+xml",
        MimeExtensions {
            preferred: "gml",
            all: &["gml"],
        },
    ),
    (
        "application/gpx+xml",
        MimeExtensions {
            preferred: "gpx",
            all: &["gpx"],
        },
    ),
    (
        "application/gxf",
        MimeExtensions {
            preferred: "gxf",
            all: &["gxf"],
        },
    ),
    (
        "application/gzip",
        MimeExtensions {
            preferred: "gz",
            all: &["gz"],
        },
    ),
    (
        "application/hjson",
        MimeExtensions {
            preferred: "hjson",
            all: &["hjson"],
        },
    ),
    (
        "application/hyperstudio",
        MimeExtensions {
            preferred: "stk",
            all: &["stk"],
        },
    ),
    (
        "application/inkml+xml",
        MimeExtensions {
            preferred: "ink",
            all: &["ink", "inkml"],
        },
    ),
    (
        "application/ipfix",
        MimeExtensions {
            preferred: "ipfix",
            all: &["ipfix"],
        },
    ),
    (
        "application/its+xml",
        MimeExtensions {
            preferred: "its",
            all: &["its"],
        },
    ),
    (
        "application/java-archive",
        MimeExtensions {
            preferred: "jar",
            all: &["jar", "war", "ear"],
        },
    ),
    (
        "application/java-serialized-object",
        MimeExtensions {
            preferred: "ser",
            all: &["ser"],
        },
    ),
    (
        "application/java-vm",
        MimeExtensions {
            preferred: "class",
            all: &["class"],
        },
    ),
    (
        "application/javascript",
        MimeExtensions {
            preferred: "js",
            all: &["js"],
        },
    ),
    (
        "application/json",
        MimeExtensions {
            preferred: "json",
            all: &["json", "map"],
        },
    ),
    (
        "application/json5",
        MimeExtensions {
            preferred: "json5",
            all: &["json5"],
        },
    ),
    (
        "application/jsonml+json",
        MimeExtensions {
            preferred: "jsonml",
            all: &["jsonml"],
        },
    ),
    (
        "application/ld+json",
        MimeExtensions {
            preferred: "jsonld",
            all: &["jsonld"],
        },
    ),
    (
        "application/lgr+xml",
        MimeExtensions {
            preferred: "lgr",
            all: &["lgr"],
        },
    ),
    (
        "application/lost+xml",
        MimeExtensions {
            preferred: "lostxml",
            all: &["lostxml"],
        },
    ),
    (
        "application/mac-binhex40",
        MimeExtensions {
            preferred: "hqx",
            all: &["hqx"],
        },
    ),
    (
        "application/mac-compactpro",
        MimeExtensions {
            preferred: "cpt",
            all: &["cpt"],
        },
    ),
    (
        "application/mads+xml",
        MimeExtensions {
            preferred: "mads",
            all: &["mads"],
        },
    ),
    (
        "application/manifest+json",
        MimeExtensions {
            preferred: "webmanifest",
            all: &["webmanifest"],
        },
    ),
    (
        "application/marc",
        MimeExtensions {
            preferred: "mrc",
            all: &["mrc"],
        },
    ),
    (
        "application/marcxml+xml",
        MimeExtensions {
            preferred: "mrcx",
            all: &["mrcx"],
        },
    ),
    (
        "application/mathematica",
        MimeExtensions {
            preferred: "ma",
            all: &["ma", "nb", "mb"],
        },
    ),
    (
        "application/mathml+xml",
        MimeExtensions {
            preferred: "mathml",
            all: &["mathml"],
        },
    ),
    (
        "application/mbox",
        MimeExtensions {
            preferred: "mbox",
            all: &["mbox"],
        },
    ),
    (
        "application/media-policy-dataset+xml",
        MimeExtensions {
            preferred: "mpf",
            all: &["mpf"],
        },
    ),
    (
        "application/mediaservercontrol+xml",
        MimeExtensions {
            preferred: "mscml",
            all: &["mscml"],
        },
    ),
    (
        "application/metalink+xml",
        MimeExtensions {
            preferred: "metalink",
            all: &["metalink"],
        },
    ),
    (
        "application/metalink4+xml",
        MimeExtensions {
            preferred: "meta4",
            all: &["meta4"],
        },
    ),
    (
        "application/mets+xml",
        MimeExtensions {
            preferred: "mets",
            all: &["mets"],
        },
    ),
    (
        "application/mmt-aei+xml",
        MimeExtensions {
            preferred: "maei",
            all: &["maei"],
        },
    ),
    (
        "application/mmt-usd+xml",
        MimeExtensions {
            preferred: "musd",
            all: &["musd"],
        },
    ),
    (
        "application/mods+xml",
        MimeExtensions {
            preferred: "mods",
            all: &["mods"],
        },
    ),
    (
        "application/mp21",
        MimeExtensions {
            preferred: "m21",
            all: &["m21", "mp21"],
        },
    ),
    (
        "application/mp4",
        MimeExtensions {
            preferred: "mp4",
            all: &["mp4", "mpg4", "mp4s", "m4p"],
        },
    ),
    (
        "application/msix",
        MimeExtensions {
            preferred: "msix",
            all: &["msix"],
        },
    ),
    (
        "application/msixbundle",
        MimeExtensions {
            preferred: "msixbundle",
            all: &["msixbundle"],
        },
    ),
    (
        "application/msword",
        MimeExtensions {
            preferred: "doc",
            all: &["doc", "dot"],
        },
    ),
    (
        "application/mxf",
        MimeExtensions {
            preferred: "mxf",
            all: &["mxf"],
        },
    ),
    (
        "application/n-quads",
        MimeExtensions {
            preferred: "nq",
            all: &["nq"],
        },
    ),
    (
        "application/n-triples",
        MimeExtensions {
            preferred: "nt",
            all: &["nt"],
        },
    ),
    (
        "application/node",
        MimeExtensions {
            preferred: "cjs",
            all: &["cjs"],
        },
    ),
    (
        "application/octet-stream",
        MimeExtensions {
            preferred: "bin",
            all: &[
                "bin", "dms", "lrf", "mar", "so", "dist", "distz", "pkg", "bpk", "dump", "elc",
                "deploy", "exe", "dll", "deb", "dmg", "iso", "img", "msi", "msp", "msm", "buffer",
            ],
        },
    ),
    (
        "application/oda",
        MimeExtensions {
            preferred: "oda",
            all: &["oda"],
        },
    ),
    (
        "application/oebps-package+xml",
        MimeExtensions {
            preferred: "opf",
            all: &["opf"],
        },
    ),
    (
        "application/ogg",
        MimeExtensions {
            preferred: "ogx",
            all: &["ogx"],
        },
    ),
    (
        "application/omdoc+xml",
        MimeExtensions {
            preferred: "omdoc",
            all: &["omdoc"],
        },
    ),
    (
        "application/onenote",
        MimeExtensions {
            preferred: "onetoc",
            all: &["onetoc", "onetoc2", "onetmp", "onepkg", "one", "onea"],
        },
    ),
    (
        "application/oxps",
        MimeExtensions {
            preferred: "oxps",
            all: &["oxps"],
        },
    ),
    (
        "application/p2p-overlay+xml",
        MimeExtensions {
            preferred: "relo",
            all: &["relo"],
        },
    ),
    (
        "application/patch-ops-error+xml",
        MimeExtensions {
            preferred: "xer",
            all: &["xer"],
        },
    ),
    (
        "application/pdf",
        MimeExtensions {
            preferred: "pdf",
            all: &["pdf"],
        },
    ),
    (
        "application/pgp-encrypted",
        MimeExtensions {
            preferred: "pgp",
            all: &["pgp"],
        },
    ),
    (
        "application/pgp-keys",
        MimeExtensions {
            preferred: "asc",
            all: &["asc"],
        },
    ),
    (
        "application/pgp-signature",
        MimeExtensions {
            preferred: "sig",
            all: &["sig", "asc"],
        },
    ),
    (
        "application/pics-rules",
        MimeExtensions {
            preferred: "prf",
            all: &["prf"],
        },
    ),
    (
        "application/pkcs10",
        MimeExtensions {
            preferred: "p10",
            all: &["p10"],
        },
    ),
    (
        "application/pkcs7-mime",
        MimeExtensions {
            preferred: "p7m",
            all: &["p7m", "p7c"],
        },
    ),
    (
        "application/pkcs7-signature",
        MimeExtensions {
            preferred: "p7s",
            all: &["p7s"],
        },
    ),
    (
        "application/pkcs8",
        MimeExtensions {
            preferred: "p8",
            all: &["p8"],
        },
    ),
    (
        "application/pkix-attr-cert",
        MimeExtensions {
            preferred: "ac",
            all: &["ac"],
        },
    ),
    (
        "application/pkix-cert",
        MimeExtensions {
            preferred: "cer",
            all: &["cer"],
        },
    ),
    (
        "application/pkix-crl",
        MimeExtensions {
            preferred: "crl",
            all: &["crl"],
        },
    ),
    (
        "application/pkix-pkipath",
        MimeExtensions {
            preferred: "pkipath",
            all: &["pkipath"],
        },
    ),
    (
        "application/pkixcmp",
        MimeExtensions {
            preferred: "pki",
            all: &["pki"],
        },
    ),
    (
        "application/pls+xml",
        MimeExtensions {
            preferred: "pls",
            all: &["pls"],
        },
    ),
    (
        "application/postscript",
        MimeExtensions {
            preferred: "ai",
            all: &["ai", "eps", "ps"],
        },
    ),
    (
        "application/provenance+xml",
        MimeExtensions {
            preferred: "provx",
            all: &["provx"],
        },
    ),
    (
        "application/prs.cww",
        MimeExtensions {
            preferred: "cww",
            all: &["cww"],
        },
    ),
    (
        "application/prs.xsf+xml",
        MimeExtensions {
            preferred: "xsf",
            all: &["xsf"],
        },
    ),
    (
        "application/pskc+xml",
        MimeExtensions {
            preferred: "pskcxml",
            all: &["pskcxml"],
        },
    ),
    (
        "application/raml+yaml",
        MimeExtensions {
            preferred: "raml",
            all: &["raml"],
        },
    ),
    (
        "application/rdf+xml",
        MimeExtensions {
            preferred: "rdf",
            all: &["rdf", "owl"],
        },
    ),
    (
        "application/reginfo+xml",
        MimeExtensions {
            preferred: "rif",
            all: &["rif"],
        },
    ),
    (
        "application/relax-ng-compact-syntax",
        MimeExtensions {
            preferred: "rnc",
            all: &["rnc"],
        },
    ),
    (
        "application/resource-lists+xml",
        MimeExtensions {
            preferred: "rl",
            all: &["rl"],
        },
    ),
    (
        "application/resource-lists-diff+xml",
        MimeExtensions {
            preferred: "rld",
            all: &["rld"],
        },
    ),
    (
        "application/rls-services+xml",
        MimeExtensions {
            preferred: "rs",
            all: &["rs"],
        },
    ),
    (
        "application/route-apd+xml",
        MimeExtensions {
            preferred: "rapd",
            all: &["rapd"],
        },
    ),
    (
        "application/route-s-tsid+xml",
        MimeExtensions {
            preferred: "sls",
            all: &["sls"],
        },
    ),
    (
        "application/route-usd+xml",
        MimeExtensions {
            preferred: "rusd",
            all: &["rusd"],
        },
    ),
    (
        "application/rpki-ghostbusters",
        MimeExtensions {
            preferred: "gbr",
            all: &["gbr"],
        },
    ),
    (
        "application/rpki-manifest",
        MimeExtensions {
            preferred: "mft",
            all: &["mft"],
        },
    ),
    (
        "application/rpki-roa",
        MimeExtensions {
            preferred: "roa",
            all: &["roa"],
        },
    ),
    (
        "application/rsd+xml",
        MimeExtensions {
            preferred: "rsd",
            all: &["rsd"],
        },
    ),
    (
        "application/rss+xml",
        MimeExtensions {
            preferred: "rss",
            all: &["rss"],
        },
    ),
    (
        "application/rtf",
        MimeExtensions {
            preferred: "rtf",
            all: &["rtf"],
        },
    ),
    (
        "application/sbml+xml",
        MimeExtensions {
            preferred: "sbml",
            all: &["sbml"],
        },
    ),
    (
        "application/scvp-cv-request",
        MimeExtensions {
            preferred: "scq",
            all: &["scq"],
        },
    ),
    (
        "application/scvp-cv-response",
        MimeExtensions {
            preferred: "scs",
            all: &["scs"],
        },
    ),
    (
        "application/scvp-vp-request",
        MimeExtensions {
            preferred: "spq",
            all: &["spq"],
        },
    ),
    (
        "application/scvp-vp-response",
        MimeExtensions {
            preferred: "spp",
            all: &["spp"],
        },
    ),
    (
        "application/sdp",
        MimeExtensions {
            preferred: "sdp",
            all: &["sdp"],
        },
    ),
    (
        "application/senml+xml",
        MimeExtensions {
            preferred: "senmlx",
            all: &["senmlx"],
        },
    ),
    (
        "application/sensml+xml",
        MimeExtensions {
            preferred: "sensmlx",
            all: &["sensmlx"],
        },
    ),
    (
        "application/set-payment-initiation",
        MimeExtensions {
            preferred: "setpay",
            all: &["setpay"],
        },
    ),
    (
        "application/set-registration-initiation",
        MimeExtensions {
            preferred: "setreg",
            all: &["setreg"],
        },
    ),
    (
        "application/shf+xml",
        MimeExtensions {
            preferred: "shf",
            all: &["shf"],
        },
    ),
    (
        "application/sieve",
        MimeExtensions {
            preferred: "siv",
            all: &["siv", "sieve"],
        },
    ),
    (
        "application/smil+xml",
        MimeExtensions {
            preferred: "smi",
            all: &["smi", "smil"],
        },
    ),
    (
        "application/sparql-query",
        MimeExtensions {
            preferred: "rq",
            all: &["rq"],
        },
    ),
    (
        "application/sparql-results+xml",
        MimeExtensions {
            preferred: "srx",
            all: &["srx"],
        },
    ),
    (
        "application/sql",
        MimeExtensions {
            preferred: "sql",
            all: &["sql"],
        },
    ),
    (
        "application/srgs",
        MimeExtensions {
            preferred: "gram",
            all: &["gram"],
        },
    ),
    (
        "application/srgs+xml",
        MimeExtensions {
            preferred: "grxml",
            all: &["grxml"],
        },
    ),
    (
        "application/sru+xml",
        MimeExtensions {
            preferred: "sru",
            all: &["sru"],
        },
    ),
    (
        "application/ssdl+xml",
        MimeExtensions {
            preferred: "ssdl",
            all: &["ssdl"],
        },
    ),
    (
        "application/ssml+xml",
        MimeExtensions {
            preferred: "ssml",
            all: &["ssml"],
        },
    ),
    (
        "application/swid+xml",
        MimeExtensions {
            preferred: "swidtag",
            all: &["swidtag"],
        },
    ),
    (
        "application/tei+xml",
        MimeExtensions {
            preferred: "tei",
            all: &["tei", "teicorpus"],
        },
    ),
    (
        "application/thraud+xml",
        MimeExtensions {
            preferred: "tfi",
            all: &["tfi"],
        },
    ),
    (
        "application/timestamped-data",
        MimeExtensions {
            preferred: "tsd",
            all: &["tsd"],
        },
    ),
    (
        "application/toml",
        MimeExtensions {
            preferred: "toml",
            all: &["toml"],
        },
    ),
    (
        "application/trig",
        MimeExtensions {
            preferred: "trig",
            all: &["trig"],
        },
    ),
    (
        "application/ttml+xml",
        MimeExtensions {
            preferred: "ttml",
            all: &["ttml"],
        },
    ),
    (
        "application/ubjson",
        MimeExtensions {
            preferred: "ubj",
            all: &["ubj"],
        },
    ),
    (
        "application/urc-ressheet+xml",
        MimeExtensions {
            preferred: "rsheet",
            all: &["rsheet"],
        },
    ),
    (
        "application/urc-targetdesc+xml",
        MimeExtensions {
            preferred: "td",
            all: &["td"],
        },
    ),
    (
        "application/vnd.1000minds.decision-model+xml",
        MimeExtensions {
            preferred: "1km",
            all: &["1km"],
        },
    ),
    (
        "application/vnd.3gpp.pic-bw-large",
        MimeExtensions {
            preferred: "plb",
            all: &["plb"],
        },
    ),
    (
        "application/vnd.3gpp.pic-bw-small",
        MimeExtensions {
            preferred: "psb",
            all: &["psb"],
        },
    ),
    (
        "application/vnd.3gpp.pic-bw-var",
        MimeExtensions {
            preferred: "pvb",
            all: &["pvb"],
        },
    ),
    (
        "application/vnd.3gpp2.tcap",
        MimeExtensions {
            preferred: "tcap",
            all: &["tcap"],
        },
    ),
    (
        "application/vnd.3m.post-it-notes",
        MimeExtensions {
            preferred: "pwn",
            all: &["pwn"],
        },
    ),
    (
        "application/vnd.accpac.simply.aso",
        MimeExtensions {
            preferred: "aso",
            all: &["aso"],
        },
    ),
    (
        "application/vnd.accpac.simply.imp",
        MimeExtensions {
            preferred: "imp",
            all: &["imp"],
        },
    ),
    (
        "application/vnd.acucobol",
        MimeExtensions {
            preferred: "acu",
            all: &["acu"],
        },
    ),
    (
        "application/vnd.acucorp",
        MimeExtensions {
            preferred: "atc",
            all: &["atc", "acutc"],
        },
    ),
    (
        "application/vnd.adobe.air-application-installer-package+zip",
        MimeExtensions {
            preferred: "air",
            all: &["air"],
        },
    ),
    (
        "application/vnd.adobe.formscentral.fcdt",
        MimeExtensions {
            preferred: "fcdt",
            all: &["fcdt"],
        },
    ),
    (
        "application/vnd.adobe.fxp",
        MimeExtensions {
            preferred: "fxp",
            all: &["fxp", "fxpl"],
        },
    ),
    (
        "application/vnd.adobe.xdp+xml",
        MimeExtensions {
            preferred: "xdp",
            all: &["xdp"],
        },
    ),
    (
        "application/vnd.adobe.xfdf",
        MimeExtensions {
            preferred: "xfdf",
            all: &["xfdf"],
        },
    ),
    (
        "application/vnd.age",
        MimeExtensions {
            preferred: "age",
            all: &["age"],
        },
    ),
    (
        "application/vnd.ahead.space",
        MimeExtensions {
            preferred: "ahead",
            all: &["ahead"],
        },
    ),
    (
        "application/vnd.airzip.filesecure.azf",
        MimeExtensions {
            preferred: "azf",
            all: &["azf"],
        },
    ),
    (
        "application/vnd.airzip.filesecure.azs",
        MimeExtensions {
            preferred: "azs",
            all: &["azs"],
        },
    ),
    (
        "application/vnd.amazon.ebook",
        MimeExtensions {
            preferred: "azw",
            all: &["azw"],
        },
    ),
    (
        "application/vnd.americandynamics.acc",
        MimeExtensions {
            preferred: "acc",
            all: &["acc"],
        },
    ),
    (
        "application/vnd.amiga.ami",
        MimeExtensions {
            preferred: "ami",
            all: &["ami"],
        },
    ),
    (
        "application/vnd.android.package-archive",
        MimeExtensions {
            preferred: "apk",
            all: &["apk"],
        },
    ),
    (
        "application/vnd.anser-web-certificate-issue-initiation",
        MimeExtensions {
            preferred: "cii",
            all: &["cii"],
        },
    ),
    (
        "application/vnd.anser-web-funds-transfer-initiation",
        MimeExtensions {
            preferred: "fti",
            all: &["fti"],
        },
    ),
    (
        "application/vnd.antix.game-component",
        MimeExtensions {
            preferred: "atx",
            all: &["atx"],
        },
    ),
    (
        "application/vnd.apple.installer+xml",
        MimeExtensions {
            preferred: "mpkg",
            all: &["mpkg"],
        },
    ),
    (
        "application/vnd.apple.keynote",
        MimeExtensions {
            preferred: "key",
            all: &["key"],
        },
    ),
    (
        "application/vnd.apple.mpegurl",
        MimeExtensions {
            preferred: "m3u8",
            all: &["m3u8"],
        },
    ),
    (
        "application/vnd.apple.numbers",
        MimeExtensions {
            preferred: "numbers",
            all: &["numbers"],
        },
    ),
    (
        "application/vnd.apple.pages",
        MimeExtensions {
            preferred: "pages",
            all: &["pages"],
        },
    ),
    (
        "application/vnd.apple.pkpass",
        MimeExtensions {
            preferred: "pkpass",
            all: &["pkpass"],
        },
    ),
    (
        "application/vnd.aristanetworks.swi",
        MimeExtensions {
            preferred: "swi",
            all: &["swi"],
        },
    ),
    (
        "application/vnd.astraea-software.iota",
        MimeExtensions {
            preferred: "iota",
            all: &["iota"],
        },
    ),
    (
        "application/vnd.audiograph",
        MimeExtensions {
            preferred: "aep",
            all: &["aep"],
        },
    ),
    (
        "application/vnd.autodesk.fbx",
        MimeExtensions {
            preferred: "fbx",
            all: &["fbx"],
        },
    ),
    (
        "application/vnd.balsamiq.bmml+xml",
        MimeExtensions {
            preferred: "bmml",
            all: &["bmml"],
        },
    ),
    (
        "application/vnd.blueice.multipass",
        MimeExtensions {
            preferred: "mpm",
            all: &["mpm"],
        },
    ),
    (
        "application/vnd.bmi",
        MimeExtensions {
            preferred: "bmi",
            all: &["bmi"],
        },
    ),
    (
        "application/vnd.businessobjects",
        MimeExtensions {
            preferred: "rep",
            all: &["rep"],
        },
    ),
    (
        "application/vnd.chemdraw+xml",
        MimeExtensions {
            preferred: "cdxml",
            all: &["cdxml"],
        },
    ),
    (
        "application/vnd.chipnuts.karaoke-mmd",
        MimeExtensions {
            preferred: "mmd",
            all: &["mmd"],
        },
    ),
    (
        "application/vnd.cinderella",
        MimeExtensions {
            preferred: "cdy",
            all: &["cdy"],
        },
    ),
    (
        "application/vnd.citationstyles.style+xml",
        MimeExtensions {
            preferred: "csl",
            all: &["csl"],
        },
    ),
    (
        "application/vnd.claymore",
        MimeExtensions {
            preferred: "cla",
            all: &["cla"],
        },
    ),
    (
        "application/vnd.cloanto.rp9",
        MimeExtensions {
            preferred: "rp9",
            all: &["rp9"],
        },
    ),
    (
        "application/vnd.clonk.c4group",
        MimeExtensions {
            preferred: "c4g",
            all: &["c4g", "c4d", "c4f", "c4p", "c4u"],
        },
    ),
    (
        "application/vnd.cluetrust.cartomobile-config",
        MimeExtensions {
            preferred: "c11amc",
            all: &["c11amc"],
        },
    ),
    (
        "application/vnd.cluetrust.cartomobile-config-pkg",
        MimeExtensions {
            preferred: "c11amz",
            all: &["c11amz"],
        },
    ),
    (
        "application/vnd.commonspace",
        MimeExtensions {
            preferred: "csp",
            all: &["csp"],
        },
    ),
    (
        "application/vnd.contact.cmsg",
        MimeExtensions {
            preferred: "cdbcmsg",
            all: &["cdbcmsg"],
        },
    ),
    (
        "application/vnd.cosmocaller",
        MimeExtensions {
            preferred: "cmc",
            all: &["cmc"],
        },
    ),
    (
        "application/vnd.crick.clicker",
        MimeExtensions {
            preferred: "clkx",
            all: &["clkx"],
        },
    ),
    (
        "application/vnd.crick.clicker.keyboard",
        MimeExtensions {
            preferred: "clkk",
            all: &["clkk"],
        },
    ),
    (
        "application/vnd.crick.clicker.palette",
        MimeExtensions {
            preferred: "clkp",
            all: &["clkp"],
        },
    ),
    (
        "application/vnd.crick.clicker.template",
        MimeExtensions {
            preferred: "clkt",
            all: &["clkt"],
        },
    ),
    (
        "application/vnd.crick.clicker.wordbank",
        MimeExtensions {
            preferred: "clkw",
            all: &["clkw"],
        },
    ),
    (
        "application/vnd.criticaltools.wbs+xml",
        MimeExtensions {
            preferred: "wbs",
            all: &["wbs"],
        },
    ),
    (
        "application/vnd.ctc-posml",
        MimeExtensions {
            preferred: "pml",
            all: &["pml"],
        },
    ),
    (
        "application/vnd.cups-ppd",
        MimeExtensions {
            preferred: "ppd",
            all: &["ppd"],
        },
    ),
    (
        "application/vnd.curl.car",
        MimeExtensions {
            preferred: "car",
            all: &["car"],
        },
    ),
    (
        "application/vnd.curl.pcurl",
        MimeExtensions {
            preferred: "pcurl",
            all: &["pcurl"],
        },
    ),
    (
        "application/vnd.dart",
        MimeExtensions {
            preferred: "dart",
            all: &["dart"],
        },
    ),
    (
        "application/vnd.data-vision.rdz",
        MimeExtensions {
            preferred: "rdz",
            all: &["rdz"],
        },
    ),
    (
        "application/vnd.dbf",
        MimeExtensions {
            preferred: "dbf",
            all: &["dbf"],
        },
    ),
    (
        "application/vnd.dcmp+xml",
        MimeExtensions {
            preferred: "dcmp",
            all: &["dcmp"],
        },
    ),
    (
        "application/vnd.dece.data",
        MimeExtensions {
            preferred: "uvf",
            all: &["uvf", "uvvf", "uvd", "uvvd"],
        },
    ),
    (
        "application/vnd.dece.ttml+xml",
        MimeExtensions {
            preferred: "uvt",
            all: &["uvt", "uvvt"],
        },
    ),
    (
        "application/vnd.dece.unspecified",
        MimeExtensions {
            preferred: "uvx",
            all: &["uvx", "uvvx"],
        },
    ),
    (
        "application/vnd.dece.zip",
        MimeExtensions {
            preferred: "uvz",
            all: &["uvz", "uvvz"],
        },
    ),
    (
        "application/vnd.denovo.fcselayout-link",
        MimeExtensions {
            preferred: "fe_launch",
            all: &["fe_launch"],
        },
    ),
    (
        "application/vnd.dna",
        MimeExtensions {
            preferred: "dna",
            all: &["dna"],
        },
    ),
    (
        "application/vnd.dolby.mlp",
        MimeExtensions {
            preferred: "mlp",
            all: &["mlp"],
        },
    ),
    (
        "application/vnd.dpgraph",
        MimeExtensions {
            preferred: "dpg",
            all: &["dpg"],
        },
    ),
    (
        "application/vnd.dreamfactory",
        MimeExtensions {
            preferred: "dfac",
            all: &["dfac"],
        },
    ),
    (
        "application/vnd.ds-keypoint",
        MimeExtensions {
            preferred: "kpxx",
            all: &["kpxx"],
        },
    ),
    (
        "application/vnd.dvb.ait",
        MimeExtensions {
            preferred: "ait",
            all: &["ait"],
        },
    ),
    (
        "application/vnd.dvb.service",
        MimeExtensions {
            preferred: "svc",
            all: &["svc"],
        },
    ),
    (
        "application/vnd.dynageo",
        MimeExtensions {
            preferred: "geo",
            all: &["geo"],
        },
    ),
    (
        "application/vnd.ecowin.chart",
        MimeExtensions {
            preferred: "mag",
            all: &["mag"],
        },
    ),
    (
        "application/vnd.enliven",
        MimeExtensions {
            preferred: "nml",
            all: &["nml"],
        },
    ),
    (
        "application/vnd.epson.esf",
        MimeExtensions {
            preferred: "esf",
            all: &["esf"],
        },
    ),
    (
        "application/vnd.epson.msf",
        MimeExtensions {
            preferred: "msf",
            all: &["msf"],
        },
    ),
    (
        "application/vnd.epson.quickanime",
        MimeExtensions {
            preferred: "qam",
            all: &["qam"],
        },
    ),
    (
        "application/vnd.epson.salt",
        MimeExtensions {
            preferred: "slt",
            all: &["slt"],
        },
    ),
    (
        "application/vnd.epson.ssf",
        MimeExtensions {
            preferred: "ssf",
            all: &["ssf"],
        },
    ),
    (
        "application/vnd.eszigno3+xml",
        MimeExtensions {
            preferred: "es3",
            all: &["es3", "et3"],
        },
    ),
    (
        "application/vnd.ezpix-album",
        MimeExtensions {
            preferred: "ez2",
            all: &["ez2"],
        },
    ),
    (
        "application/vnd.ezpix-package",
        MimeExtensions {
            preferred: "ez3",
            all: &["ez3"],
        },
    ),
    (
        "application/vnd.fdf",
        MimeExtensions {
            preferred: "fdf",
            all: &["fdf"],
        },
    ),
    (
        "application/vnd.fdsn.mseed",
        MimeExtensions {
            preferred: "mseed",
            all: &["mseed"],
        },
    ),
    (
        "application/vnd.fdsn.seed",
        MimeExtensions {
            preferred: "seed",
            all: &["seed", "dataless"],
        },
    ),
    (
        "application/vnd.flographit",
        MimeExtensions {
            preferred: "gph",
            all: &["gph"],
        },
    ),
    (
        "application/vnd.fluxtime.clip",
        MimeExtensions {
            preferred: "ftc",
            all: &["ftc"],
        },
    ),
    (
        "application/vnd.framemaker",
        MimeExtensions {
            preferred: "fm",
            all: &["fm", "frame", "maker", "book"],
        },
    ),
    (
        "application/vnd.frogans.fnc",
        MimeExtensions {
            preferred: "fnc",
            all: &["fnc"],
        },
    ),
    (
        "application/vnd.frogans.ltf",
        MimeExtensions {
            preferred: "ltf",
            all: &["ltf"],
        },
    ),
    (
        "application/vnd.fsc.weblaunch",
        MimeExtensions {
            preferred: "fsc",
            all: &["fsc"],
        },
    ),
    (
        "application/vnd.fujitsu.oasys",
        MimeExtensions {
            preferred: "oas",
            all: &["oas"],
        },
    ),
    (
        "application/vnd.fujitsu.oasys2",
        MimeExtensions {
            preferred: "oa2",
            all: &["oa2"],
        },
    ),
    (
        "application/vnd.fujitsu.oasys3",
        MimeExtensions {
            preferred: "oa3",
            all: &["oa3"],
        },
    ),
    (
        "application/vnd.fujitsu.oasysgp",
        MimeExtensions {
            preferred: "fg5",
            all: &["fg5"],
        },
    ),
    (
        "application/vnd.fujitsu.oasysprs",
        MimeExtensions {
            preferred: "bh2",
            all: &["bh2"],
        },
    ),
    (
        "application/vnd.fujixerox.ddd",
        MimeExtensions {
            preferred: "ddd",
            all: &["ddd"],
        },
    ),
    (
        "application/vnd.fujixerox.docuworks",
        MimeExtensions {
            preferred: "xdw",
            all: &["xdw"],
        },
    ),
    (
        "application/vnd.fujixerox.docuworks.binder",
        MimeExtensions {
            preferred: "xbd",
            all: &["xbd"],
        },
    ),
    (
        "application/vnd.fuzzysheet",
        MimeExtensions {
            preferred: "fzs",
            all: &["fzs"],
        },
    ),
    (
        "application/vnd.genomatix.tuxedo",
        MimeExtensions {
            preferred: "txd",
            all: &["txd"],
        },
    ),
    (
        "application/vnd.geogebra.file",
        MimeExtensions {
            preferred: "ggb",
            all: &["ggb"],
        },
    ),
    (
        "application/vnd.geogebra.slides",
        MimeExtensions {
            preferred: "ggs",
            all: &["ggs"],
        },
    ),
    (
        "application/vnd.geogebra.tool",
        MimeExtensions {
            preferred: "ggt",
            all: &["ggt"],
        },
    ),
    (
        "application/vnd.geometry-explorer",
        MimeExtensions {
            preferred: "gex",
            all: &["gex", "gre"],
        },
    ),
    (
        "application/vnd.geonext",
        MimeExtensions {
            preferred: "gxt",
            all: &["gxt"],
        },
    ),
    (
        "application/vnd.geoplan",
        MimeExtensions {
            preferred: "g2w",
            all: &["g2w"],
        },
    ),
    (
        "application/vnd.geospace",
        MimeExtensions {
            preferred: "g3w",
            all: &["g3w"],
        },
    ),
    (
        "application/vnd.gmx",
        MimeExtensions {
            preferred: "gmx",
            all: &["gmx"],
        },
    ),
    (
        "application/vnd.google-apps.document",
        MimeExtensions {
            preferred: "gdoc",
            all: &["gdoc"],
        },
    ),
    (
        "application/vnd.google-apps.drawing",
        MimeExtensions {
            preferred: "gdraw",
            all: &["gdraw"],
        },
    ),
    (
        "application/vnd.google-apps.form",
        MimeExtensions {
            preferred: "gform",
            all: &["gform"],
        },
    ),
    (
        "application/vnd.google-apps.jam",
        MimeExtensions {
            preferred: "gjam",
            all: &["gjam"],
        },
    ),
    (
        "application/vnd.google-apps.map",
        MimeExtensions {
            preferred: "gmap",
            all: &["gmap"],
        },
    ),
    (
        "application/vnd.google-apps.presentation",
        MimeExtensions {
            preferred: "gslides",
            all: &["gslides"],
        },
    ),
    (
        "application/vnd.google-apps.script",
        MimeExtensions {
            preferred: "gscript",
            all: &["gscript"],
        },
    ),
    (
        "application/vnd.google-apps.site",
        MimeExtensions {
            preferred: "gsite",
            all: &["gsite"],
        },
    ),
    (
        "application/vnd.google-apps.spreadsheet",
        MimeExtensions {
            preferred: "gsheet",
            all: &["gsheet"],
        },
    ),
    (
        "application/vnd.google-earth.kml+xml",
        MimeExtensions {
            preferred: "kml",
            all: &["kml"],
        },
    ),
    (
        "application/vnd.google-earth.kmz",
        MimeExtensions {
            preferred: "kmz",
            all: &["kmz"],
        },
    ),
    (
        "application/vnd.gov.sk.xmldatacontainer+xml",
        MimeExtensions {
            preferred: "xdcf",
            all: &["xdcf"],
        },
    ),
    (
        "application/vnd.grafeq",
        MimeExtensions {
            preferred: "gqf",
            all: &["gqf", "gqs"],
        },
    ),
    (
        "application/vnd.groove-account",
        MimeExtensions {
            preferred: "gac",
            all: &["gac"],
        },
    ),
    (
        "application/vnd.groove-help",
        MimeExtensions {
            preferred: "ghf",
            all: &["ghf"],
        },
    ),
    (
        "application/vnd.groove-identity-message",
        MimeExtensions {
            preferred: "gim",
            all: &["gim"],
        },
    ),
    (
        "application/vnd.groove-injector",
        MimeExtensions {
            preferred: "grv",
            all: &["grv"],
        },
    ),
    (
        "application/vnd.groove-tool-message",
        MimeExtensions {
            preferred: "gtm",
            all: &["gtm"],
        },
    ),
    (
        "application/vnd.groove-tool-template",
        MimeExtensions {
            preferred: "tpl",
            all: &["tpl"],
        },
    ),
    (
        "application/vnd.groove-vcard",
        MimeExtensions {
            preferred: "vcg",
            all: &["vcg"],
        },
    ),
    (
        "application/vnd.hal+xml",
        MimeExtensions {
            preferred: "hal",
            all: &["hal"],
        },
    ),
    (
        "application/vnd.handheld-entertainment+xml",
        MimeExtensions {
            preferred: "zmm",
            all: &["zmm"],
        },
    ),
    (
        "application/vnd.hbci",
        MimeExtensions {
            preferred: "hbci",
            all: &["hbci"],
        },
    ),
    (
        "application/vnd.hhe.lesson-player",
        MimeExtensions {
            preferred: "les",
            all: &["les"],
        },
    ),
    (
        "application/vnd.hp-hpgl",
        MimeExtensions {
            preferred: "hpgl",
            all: &["hpgl"],
        },
    ),
    (
        "application/vnd.hp-hpid",
        MimeExtensions {
            preferred: "hpid",
            all: &["hpid"],
        },
    ),
    (
        "application/vnd.hp-hps",
        MimeExtensions {
            preferred: "hps",
            all: &["hps"],
        },
    ),
    (
        "application/vnd.hp-jlyt",
        MimeExtensions {
            preferred: "jlt",
            all: &["jlt"],
        },
    ),
    (
        "application/vnd.hp-pcl",
        MimeExtensions {
            preferred: "pcl",
            all: &["pcl"],
        },
    ),
    (
        "application/vnd.hp-pclxl",
        MimeExtensions {
            preferred: "pclxl",
            all: &["pclxl"],
        },
    ),
    (
        "application/vnd.hydrostatix.sof-data",
        MimeExtensions {
            preferred: "sfd-hdstx",
            all: &["sfd-hdstx"],
        },
    ),
    (
        "application/vnd.ibm.minipay",
        MimeExtensions {
            preferred: "mpy",
            all: &["mpy"],
        },
    ),
    (
        "application/vnd.ibm.modcap",
        MimeExtensions {
            preferred: "afp",
            all: &["afp", "listafp", "list3820"],
        },
    ),
    (
        "application/vnd.ibm.rights-management",
        MimeExtensions {
            preferred: "irm",
            all: &["irm"],
        },
    ),
    (
        "application/vnd.ibm.secure-container",
        MimeExtensions {
            preferred: "sc",
            all: &["sc"],
        },
    ),
    (
        "application/vnd.iccprofile",
        MimeExtensions {
            preferred: "icc",
            all: &["icc", "icm"],
        },
    ),
    (
        "application/vnd.igloader",
        MimeExtensions {
            preferred: "igl",
            all: &["igl"],
        },
    ),
    (
        "application/vnd.immervision-ivp",
        MimeExtensions {
            preferred: "ivp",
            all: &["ivp"],
        },
    ),
    (
        "application/vnd.immervision-ivu",
        MimeExtensions {
            preferred: "ivu",
            all: &["ivu"],
        },
    ),
    (
        "application/vnd.insors.igm",
        MimeExtensions {
            preferred: "igm",
            all: &["igm"],
        },
    ),
    (
        "application/vnd.intercon.formnet",
        MimeExtensions {
            preferred: "xpw",
            all: &["xpw", "xpx"],
        },
    ),
    (
        "application/vnd.intergeo",
        MimeExtensions {
            preferred: "i2g",
            all: &["i2g"],
        },
    ),
    (
        "application/vnd.intu.qbo",
        MimeExtensions {
            preferred: "qbo",
            all: &["qbo"],
        },
    ),
    (
        "application/vnd.intu.qfx",
        MimeExtensions {
            preferred: "qfx",
            all: &["qfx"],
        },
    ),
    (
        "application/vnd.ipunplugged.rcprofile",
        MimeExtensions {
            preferred: "rcprofile",
            all: &["rcprofile"],
        },
    ),
    (
        "application/vnd.irepository.package+xml",
        MimeExtensions {
            preferred: "irp",
            all: &["irp"],
        },
    ),
    (
        "application/vnd.is-xpr",
        MimeExtensions {
            preferred: "xpr",
            all: &["xpr"],
        },
    ),
    (
        "application/vnd.isac.fcs",
        MimeExtensions {
            preferred: "fcs",
            all: &["fcs"],
        },
    ),
    (
        "application/vnd.jam",
        MimeExtensions {
            preferred: "jam",
            all: &["jam"],
        },
    ),
    (
        "application/vnd.jcp.javame.midlet-rms",
        MimeExtensions {
            preferred: "rms",
            all: &["rms"],
        },
    ),
    (
        "application/vnd.jisp",
        MimeExtensions {
            preferred: "jisp",
            all: &["jisp"],
        },
    ),
    (
        "application/vnd.joost.joda-archive",
        MimeExtensions {
            preferred: "joda",
            all: &["joda"],
        },
    ),
    (
        "application/vnd.kahootz",
        MimeExtensions {
            preferred: "ktz",
            all: &["ktz", "ktr"],
        },
    ),
    (
        "application/vnd.kde.karbon",
        MimeExtensions {
            preferred: "karbon",
            all: &["karbon"],
        },
    ),
    (
        "application/vnd.kde.kchart",
        MimeExtensions {
            preferred: "chrt",
            all: &["chrt"],
        },
    ),
    (
        "application/vnd.kde.kformula",
        MimeExtensions {
            preferred: "kfo",
            all: &["kfo"],
        },
    ),
    (
        "application/vnd.kde.kivio",
        MimeExtensions {
            preferred: "flw",
            all: &["flw"],
        },
    ),
    (
        "application/vnd.kde.kontour",
        MimeExtensions {
            preferred: "kon",
            all: &["kon"],
        },
    ),
    (
        "application/vnd.kde.kpresenter",
        MimeExtensions {
            preferred: "kpr",
            all: &["kpr", "kpt"],
        },
    ),
    (
        "application/vnd.kde.kspread",
        MimeExtensions {
            preferred: "ksp",
            all: &["ksp"],
        },
    ),
    (
        "application/vnd.kde.kword",
        MimeExtensions {
            preferred: "kwd",
            all: &["kwd", "kwt"],
        },
    ),
    (
        "application/vnd.kenameaapp",
        MimeExtensions {
            preferred: "htke",
            all: &["htke"],
        },
    ),
    (
        "application/vnd.kidspiration",
        MimeExtensions {
            preferred: "kia",
            all: &["kia"],
        },
    ),
    (
        "application/vnd.kinar",
        MimeExtensions {
            preferred: "kne",
            all: &["kne", "knp"],
        },
    ),
    (
        "application/vnd.koan",
        MimeExtensions {
            preferred: "skp",
            all: &["skp", "skd", "skt", "skm"],
        },
    ),
    (
        "application/vnd.kodak-descriptor",
        MimeExtensions {
            preferred: "sse",
            all: &["sse"],
        },
    ),
    (
        "application/vnd.las.las+xml",
        MimeExtensions {
            preferred: "lasxml",
            all: &["lasxml"],
        },
    ),
    (
        "application/vnd.llamagraphics.life-balance.desktop",
        MimeExtensions {
            preferred: "lbd",
            all: &["lbd"],
        },
    ),
    (
        "application/vnd.llamagraphics.life-balance.exchange+xml",
        MimeExtensions {
            preferred: "lbe",
            all: &["lbe"],
        },
    ),
    (
        "application/vnd.lotus-1-2-3",
        MimeExtensions {
            preferred: "123",
            all: &["123"],
        },
    ),
    (
        "application/vnd.lotus-approach",
        MimeExtensions {
            preferred: "apr",
            all: &["apr"],
        },
    ),
    (
        "application/vnd.lotus-freelance",
        MimeExtensions {
            preferred: "pre",
            all: &["pre"],
        },
    ),
    (
        "application/vnd.lotus-notes",
        MimeExtensions {
            preferred: "nsf",
            all: &["nsf"],
        },
    ),
    (
        "application/vnd.lotus-organizer",
        MimeExtensions {
            preferred: "org",
            all: &["org"],
        },
    ),
    (
        "application/vnd.lotus-screencam",
        MimeExtensions {
            preferred: "scm",
            all: &["scm"],
        },
    ),
    (
        "application/vnd.lotus-wordpro",
        MimeExtensions {
            preferred: "lwp",
            all: &["lwp"],
        },
    ),
    (
        "application/vnd.macports.portpkg",
        MimeExtensions {
            preferred: "portpkg",
            all: &["portpkg"],
        },
    ),
    (
        "application/vnd.mapbox-vector-tile",
        MimeExtensions {
            preferred: "mvt",
            all: &["mvt"],
        },
    ),
    (
        "application/vnd.mcd",
        MimeExtensions {
            preferred: "mcd",
            all: &["mcd"],
        },
    ),
    (
        "application/vnd.medcalcdata",
        MimeExtensions {
            preferred: "mc1",
            all: &["mc1"],
        },
    ),
    (
        "application/vnd.mediastation.cdkey",
        MimeExtensions {
            preferred: "cdkey",
            all: &["cdkey"],
        },
    ),
    (
        "application/vnd.mfer",
        MimeExtensions {
            preferred: "mwf",
            all: &["mwf"],
        },
    ),
    (
        "application/vnd.mfmp",
        MimeExtensions {
            preferred: "mfm",
            all: &["mfm"],
        },
    ),
    (
        "application/vnd.micrografx.flo",
        MimeExtensions {
            preferred: "flo",
            all: &["flo"],
        },
    ),
    (
        "application/vnd.micrografx.igx",
        MimeExtensions {
            preferred: "igx",
            all: &["igx"],
        },
    ),
    (
        "application/vnd.mif",
        MimeExtensions {
            preferred: "mif",
            all: &["mif"],
        },
    ),
    (
        "application/vnd.mobius.daf",
        MimeExtensions {
            preferred: "daf",
            all: &["daf"],
        },
    ),
    (
        "application/vnd.mobius.dis",
        MimeExtensions {
            preferred: "dis",
            all: &["dis"],
        },
    ),
    (
        "application/vnd.mobius.mbk",
        MimeExtensions {
            preferred: "mbk",
            all: &["mbk"],
        },
    ),
    (
        "application/vnd.mobius.mqy",
        MimeExtensions {
            preferred: "mqy",
            all: &["mqy"],
        },
    ),
    (
        "application/vnd.mobius.msl",
        MimeExtensions {
            preferred: "msl",
            all: &["msl"],
        },
    ),
    (
        "application/vnd.mobius.plc",
        MimeExtensions {
            preferred: "plc",
            all: &["plc"],
        },
    ),
    (
        "application/vnd.mobius.txf",
        MimeExtensions {
            preferred: "txf",
            all: &["txf"],
        },
    ),
    (
        "application/vnd.mophun.application",
        MimeExtensions {
            preferred: "mpn",
            all: &["mpn"],
        },
    ),
    (
        "application/vnd.mophun.certificate",
        MimeExtensions {
            preferred: "mpc",
            all: &["mpc"],
        },
    ),
    (
        "application/vnd.mozilla.xul+xml",
        MimeExtensions {
            preferred: "xul",
            all: &["xul"],
        },
    ),
    (
        "application/vnd.ms-artgalry",
        MimeExtensions {
            preferred: "cil",
            all: &["cil"],
        },
    ),
    (
        "application/vnd.ms-cab-compressed",
        MimeExtensions {
            preferred: "cab",
            all: &["cab"],
        },
    ),
    (
        "application/vnd.ms-excel",
        MimeExtensions {
            preferred: "xls",
            all: &["xls", "xlm", "xla", "xlc", "xlt", "xlw"],
        },
    ),
    (
        "application/vnd.ms-excel.addin.macroenabled.12",
        MimeExtensions {
            preferred: "xlam",
            all: &["xlam"],
        },
    ),
    (
        "application/vnd.ms-excel.sheet.binary.macroenabled.12",
        MimeExtensions {
            preferred: "xlsb",
            all: &["xlsb"],
        },
    ),
    (
        "application/vnd.ms-excel.sheet.macroenabled.12",
        MimeExtensions {
            preferred: "xlsm",
            all: &["xlsm"],
        },
    ),
    (
        "application/vnd.ms-excel.template.macroenabled.12",
        MimeExtensions {
            preferred: "xltm",
            all: &["xltm"],
        },
    ),
    (
        "application/vnd.ms-fontobject",
        MimeExtensions {
            preferred: "eot",
            all: &["eot"],
        },
    ),
    (
        "application/vnd.ms-htmlhelp",
        MimeExtensions {
            preferred: "chm",
            all: &["chm"],
        },
    ),
    (
        "application/vnd.ms-ims",
        MimeExtensions {
            preferred: "ims",
            all: &["ims"],
        },
    ),
    (
        "application/vnd.ms-lrm",
        MimeExtensions {
            preferred: "lrm",
            all: &["lrm"],
        },
    ),
    (
        "application/vnd.ms-officetheme",
        MimeExtensions {
            preferred: "thmx",
            all: &["thmx"],
        },
    ),
    (
        "application/vnd.ms-outlook",
        MimeExtensions {
            preferred: "msg",
            all: &["msg"],
        },
    ),
    (
        "application/vnd.ms-pki.seccat",
        MimeExtensions {
            preferred: "cat",
            all: &["cat"],
        },
    ),
    (
        "application/vnd.ms-pki.stl",
        MimeExtensions {
            preferred: "stl",
            all: &["stl"],
        },
    ),
    (
        "application/vnd.ms-powerpoint",
        MimeExtensions {
            preferred: "ppt",
            all: &["ppt", "pps", "pot"],
        },
    ),
    (
        "application/vnd.ms-powerpoint.addin.macroenabled.12",
        MimeExtensions {
            preferred: "ppam",
            all: &["ppam"],
        },
    ),
    (
        "application/vnd.ms-powerpoint.presentation.macroenabled.12",
        MimeExtensions {
            preferred: "pptm",
            all: &["pptm"],
        },
    ),
    (
        "application/vnd.ms-powerpoint.slide.macroenabled.12",
        MimeExtensions {
            preferred: "sldm",
            all: &["sldm"],
        },
    ),
    (
        "application/vnd.ms-powerpoint.slideshow.macroenabled.12",
        MimeExtensions {
            preferred: "ppsm",
            all: &["ppsm"],
        },
    ),
    (
        "application/vnd.ms-powerpoint.template.macroenabled.12",
        MimeExtensions {
            preferred: "potm",
            all: &["potm"],
        },
    ),
    (
        "application/vnd.ms-project",
        MimeExtensions {
            preferred: "mpp",
            all: &["mpp", "mpt"],
        },
    ),
    (
        "application/vnd.ms-visio.viewer",
        MimeExtensions {
            preferred: "vdx",
            all: &["vdx"],
        },
    ),
    (
        "application/vnd.ms-word.document.macroenabled.12",
        MimeExtensions {
            preferred: "docm",
            all: &["docm"],
        },
    ),
    (
        "application/vnd.ms-word.template.macroenabled.12",
        MimeExtensions {
            preferred: "dotm",
            all: &["dotm"],
        },
    ),
    (
        "application/vnd.ms-works",
        MimeExtensions {
            preferred: "wps",
            all: &["wps", "wks", "wcm", "wdb"],
        },
    ),
    (
        "application/vnd.ms-wpl",
        MimeExtensions {
            preferred: "wpl",
            all: &["wpl"],
        },
    ),
    (
        "application/vnd.ms-xpsdocument",
        MimeExtensions {
            preferred: "xps",
            all: &["xps"],
        },
    ),
    (
        "application/vnd.mseq",
        MimeExtensions {
            preferred: "mseq",
            all: &["mseq"],
        },
    ),
    (
        "application/vnd.musician",
        MimeExtensions {
            preferred: "mus",
            all: &["mus"],
        },
    ),
    (
        "application/vnd.muvee.style",
        MimeExtensions {
            preferred: "msty",
            all: &["msty"],
        },
    ),
    (
        "application/vnd.mynfc",
        MimeExtensions {
            preferred: "taglet",
            all: &["taglet"],
        },
    ),
    (
        "application/vnd.nato.bindingdataobject+xml",
        MimeExtensions {
            preferred: "bdo",
            all: &["bdo"],
        },
    ),
    (
        "application/vnd.neurolanguage.nlu",
        MimeExtensions {
            preferred: "nlu",
            all: &["nlu"],
        },
    ),
    (
        "application/vnd.nitf",
        MimeExtensions {
            preferred: "ntf",
            all: &["ntf", "nitf"],
        },
    ),
    (
        "application/vnd.noblenet-directory",
        MimeExtensions {
            preferred: "nnd",
            all: &["nnd"],
        },
    ),
    (
        "application/vnd.noblenet-sealer",
        MimeExtensions {
            preferred: "nns",
            all: &["nns"],
        },
    ),
    (
        "application/vnd.noblenet-web",
        MimeExtensions {
            preferred: "nnw",
            all: &["nnw"],
        },
    ),
    (
        "application/vnd.nokia.n-gage.ac+xml",
        MimeExtensions {
            preferred: "ac",
            all: &["ac"],
        },
    ),
    (
        "application/vnd.nokia.n-gage.data",
        MimeExtensions {
            preferred: "ngdat",
            all: &["ngdat"],
        },
    ),
    (
        "application/vnd.nokia.n-gage.symbian.install",
        MimeExtensions {
            preferred: "n-gage",
            all: &["n-gage"],
        },
    ),
    (
        "application/vnd.nokia.radio-preset",
        MimeExtensions {
            preferred: "rpst",
            all: &["rpst"],
        },
    ),
    (
        "application/vnd.nokia.radio-presets",
        MimeExtensions {
            preferred: "rpss",
            all: &["rpss"],
        },
    ),
    (
        "application/vnd.novadigm.edm",
        MimeExtensions {
            preferred: "edm",
            all: &["edm"],
        },
    ),
    (
        "application/vnd.novadigm.edx",
        MimeExtensions {
            preferred: "edx",
            all: &["edx"],
        },
    ),
    (
        "application/vnd.novadigm.ext",
        MimeExtensions {
            preferred: "ext",
            all: &["ext"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.chart",
        MimeExtensions {
            preferred: "odc",
            all: &["odc"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.chart-template",
        MimeExtensions {
            preferred: "otc",
            all: &["otc"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.database",
        MimeExtensions {
            preferred: "odb",
            all: &["odb"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.formula",
        MimeExtensions {
            preferred: "odf",
            all: &["odf"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.formula-template",
        MimeExtensions {
            preferred: "odft",
            all: &["odft"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.graphics",
        MimeExtensions {
            preferred: "odg",
            all: &["odg"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.graphics-template",
        MimeExtensions {
            preferred: "otg",
            all: &["otg"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.image",
        MimeExtensions {
            preferred: "odi",
            all: &["odi"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.image-template",
        MimeExtensions {
            preferred: "oti",
            all: &["oti"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.presentation",
        MimeExtensions {
            preferred: "odp",
            all: &["odp"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.presentation-template",
        MimeExtensions {
            preferred: "otp",
            all: &["otp"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.spreadsheet",
        MimeExtensions {
            preferred: "ods",
            all: &["ods"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.spreadsheet-template",
        MimeExtensions {
            preferred: "ots",
            all: &["ots"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.text",
        MimeExtensions {
            preferred: "odt",
            all: &["odt"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.text-master",
        MimeExtensions {
            preferred: "odm",
            all: &["odm"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.text-template",
        MimeExtensions {
            preferred: "ott",
            all: &["ott"],
        },
    ),
    (
        "application/vnd.oasis.opendocument.text-web",
        MimeExtensions {
            preferred: "oth",
            all: &["oth"],
        },
    ),
    (
        "application/vnd.olpc-sugar",
        MimeExtensions {
            preferred: "xo",
            all: &["xo"],
        },
    ),
    (
        "application/vnd.oma.dd2+xml",
        MimeExtensions {
            preferred: "dd2",
            all: &["dd2"],
        },
    ),
    (
        "application/vnd.openblox.game+xml",
        MimeExtensions {
            preferred: "obgx",
            all: &["obgx"],
        },
    ),
    (
        "application/vnd.openofficeorg.extension",
        MimeExtensions {
            preferred: "oxt",
            all: &["oxt"],
        },
    ),
    (
        "application/vnd.openstreetmap.data+xml",
        MimeExtensions {
            preferred: "osm",
            all: &["osm"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        MimeExtensions {
            preferred: "pptx",
            all: &["pptx"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.slide",
        MimeExtensions {
            preferred: "sldx",
            all: &["sldx"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
        MimeExtensions {
            preferred: "ppsx",
            all: &["ppsx"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.template",
        MimeExtensions {
            preferred: "potx",
            all: &["potx"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        MimeExtensions {
            preferred: "xlsx",
            all: &["xlsx"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
        MimeExtensions {
            preferred: "xltx",
            all: &["xltx"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        MimeExtensions {
            preferred: "docx",
            all: &["docx"],
        },
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
        MimeExtensions {
            preferred: "dotx",
            all: &["dotx"],
        },
    ),
    (
        "application/vnd.osgeo.mapguide.package",
        MimeExtensions {
            preferred: "mgp",
            all: &["mgp"],
        },
    ),
    (
        "application/vnd.osgi.dp",
        MimeExtensions {
            preferred: "dp",
            all: &["dp"],
        },
    ),
    (
        "application/vnd.osgi.subsystem",
        MimeExtensions {
            preferred: "esa",
            all: &["esa"],
        },
    ),
    (
        "application/vnd.palm",
        MimeExtensions {
            preferred: "pdb",
            all: &["pdb", "pqa", "oprc"],
        },
    ),
    (
        "application/vnd.pawaafile",
        MimeExtensions {
            preferred: "paw",
            all: &["paw"],
        },
    ),
    (
        "application/vnd.pg.format",
        MimeExtensions {
            preferred: "str",
            all: &["str"],
        },
    ),
    (
        "application/vnd.pg.osasli",
        MimeExtensions {
            preferred: "ei6",
            all: &["ei6"],
        },
    ),
    (
        "application/vnd.picsel",
        MimeExtensions {
            preferred: "efif",
            all: &["efif"],
        },
    ),
    (
        "application/vnd.pmi.widget",
        MimeExtensions {
            preferred: "wg",
            all: &["wg"],
        },
    ),
    (
        "application/vnd.pocketlearn",
        MimeExtensions {
            preferred: "plf",
            all: &["plf"],
        },
    ),
    (
        "application/vnd.powerbuilder6",
        MimeExtensions {
            preferred: "pbd",
            all: &["pbd"],
        },
    ),
    (
        "application/vnd.previewsystems.box",
        MimeExtensions {
            preferred: "box",
            all: &["box"],
        },
    ),
    (
        "application/vnd.procrate.brushset",
        MimeExtensions {
            preferred: "brushset",
            all: &["brushset"],
        },
    ),
    (
        "application/vnd.procreate.brush",
        MimeExtensions {
            preferred: "brush",
            all: &["brush"],
        },
    ),
    (
        "application/vnd.procreate.dream",
        MimeExtensions {
            preferred: "drm",
            all: &["drm"],
        },
    ),
    (
        "application/vnd.proteus.magazine",
        MimeExtensions {
            preferred: "mgz",
            all: &["mgz"],
        },
    ),
    (
        "application/vnd.publishare-delta-tree",
        MimeExtensions {
            preferred: "qps",
            all: &["qps"],
        },
    ),
    (
        "application/vnd.pvi.ptid1",
        MimeExtensions {
            preferred: "ptid",
            all: &["ptid"],
        },
    ),
    (
        "application/vnd.pwg-xhtml-print+xml",
        MimeExtensions {
            preferred: "xhtm",
            all: &["xhtm"],
        },
    ),
    (
        "application/vnd.quark.quarkxpress",
        MimeExtensions {
            preferred: "qxd",
            all: &["qxd", "qxt", "qwd", "qwt", "qxl", "qxb"],
        },
    ),
    (
        "application/vnd.rar",
        MimeExtensions {
            preferred: "rar",
            all: &["rar"],
        },
    ),
    (
        "application/vnd.realvnc.bed",
        MimeExtensions {
            preferred: "bed",
            all: &["bed"],
        },
    ),
    (
        "application/vnd.recordare.musicxml",
        MimeExtensions {
            preferred: "mxl",
            all: &["mxl"],
        },
    ),
    (
        "application/vnd.recordare.musicxml+xml",
        MimeExtensions {
            preferred: "musicxml",
            all: &["musicxml"],
        },
    ),
    (
        "application/vnd.rig.cryptonote",
        MimeExtensions {
            preferred: "cryptonote",
            all: &["cryptonote"],
        },
    ),
    (
        "application/vnd.rim.cod",
        MimeExtensions {
            preferred: "cod",
            all: &["cod"],
        },
    ),
    (
        "application/vnd.rn-realmedia",
        MimeExtensions {
            preferred: "rm",
            all: &["rm"],
        },
    ),
    (
        "application/vnd.rn-realmedia-vbr",
        MimeExtensions {
            preferred: "rmvb",
            all: &["rmvb"],
        },
    ),
    (
        "application/vnd.route66.link66+xml",
        MimeExtensions {
            preferred: "link66",
            all: &["link66"],
        },
    ),
    (
        "application/vnd.sailingtracker.track",
        MimeExtensions {
            preferred: "st",
            all: &["st"],
        },
    ),
    (
        "application/vnd.seemail",
        MimeExtensions {
            preferred: "see",
            all: &["see"],
        },
    ),
    (
        "application/vnd.sema",
        MimeExtensions {
            preferred: "sema",
            all: &["sema"],
        },
    ),
    (
        "application/vnd.semd",
        MimeExtensions {
            preferred: "semd",
            all: &["semd"],
        },
    ),
    (
        "application/vnd.semf",
        MimeExtensions {
            preferred: "semf",
            all: &["semf"],
        },
    ),
    (
        "application/vnd.shana.informed.formdata",
        MimeExtensions {
            preferred: "ifm",
            all: &["ifm"],
        },
    ),
    (
        "application/vnd.shana.informed.formtemplate",
        MimeExtensions {
            preferred: "itp",
            all: &["itp"],
        },
    ),
    (
        "application/vnd.shana.informed.interchange",
        MimeExtensions {
            preferred: "iif",
            all: &["iif"],
        },
    ),
    (
        "application/vnd.shana.informed.package",
        MimeExtensions {
            preferred: "ipk",
            all: &["ipk"],
        },
    ),
    (
        "application/vnd.simtech-mindmapper",
        MimeExtensions {
            preferred: "twd",
            all: &["twd", "twds"],
        },
    ),
    (
        "application/vnd.smaf",
        MimeExtensions {
            preferred: "mmf",
            all: &["mmf"],
        },
    ),
    (
        "application/vnd.smart.teacher",
        MimeExtensions {
            preferred: "teacher",
            all: &["teacher"],
        },
    ),
    (
        "application/vnd.software602.filler.form+xml",
        MimeExtensions {
            preferred: "fo",
            all: &["fo"],
        },
    ),
    (
        "application/vnd.solent.sdkm+xml",
        MimeExtensions {
            preferred: "sdkm",
            all: &["sdkm", "sdkd"],
        },
    ),
    (
        "application/vnd.spotfire.dxp",
        MimeExtensions {
            preferred: "dxp",
            all: &["dxp"],
        },
    ),
    (
        "application/vnd.spotfire.sfs",
        MimeExtensions {
            preferred: "sfs",
            all: &["sfs"],
        },
    ),
    (
        "application/vnd.stardivision.calc",
        MimeExtensions {
            preferred: "sdc",
            all: &["sdc"],
        },
    ),
    (
        "application/vnd.stardivision.draw",
        MimeExtensions {
            preferred: "sda",
            all: &["sda"],
        },
    ),
    (
        "application/vnd.stardivision.impress",
        MimeExtensions {
            preferred: "sdd",
            all: &["sdd"],
        },
    ),
    (
        "application/vnd.stardivision.math",
        MimeExtensions {
            preferred: "smf",
            all: &["smf"],
        },
    ),
    (
        "application/vnd.stardivision.writer",
        MimeExtensions {
            preferred: "sdw",
            all: &["sdw", "vor"],
        },
    ),
    (
        "application/vnd.stardivision.writer-global",
        MimeExtensions {
            preferred: "sgl",
            all: &["sgl"],
        },
    ),
    (
        "application/vnd.stepmania.package",
        MimeExtensions {
            preferred: "smzip",
            all: &["smzip"],
        },
    ),
    (
        "application/vnd.stepmania.stepchart",
        MimeExtensions {
            preferred: "sm",
            all: &["sm"],
        },
    ),
    (
        "application/vnd.sun.wadl+xml",
        MimeExtensions {
            preferred: "wadl",
            all: &["wadl"],
        },
    ),
    (
        "application/vnd.sun.xml.calc",
        MimeExtensions {
            preferred: "sxc",
            all: &["sxc"],
        },
    ),
    (
        "application/vnd.sun.xml.calc.template",
        MimeExtensions {
            preferred: "stc",
            all: &["stc"],
        },
    ),
    (
        "application/vnd.sun.xml.draw",
        MimeExtensions {
            preferred: "sxd",
            all: &["sxd"],
        },
    ),
    (
        "application/vnd.sun.xml.draw.template",
        MimeExtensions {
            preferred: "std",
            all: &["std"],
        },
    ),
    (
        "application/vnd.sun.xml.impress",
        MimeExtensions {
            preferred: "sxi",
            all: &["sxi"],
        },
    ),
    (
        "application/vnd.sun.xml.impress.template",
        MimeExtensions {
            preferred: "sti",
            all: &["sti"],
        },
    ),
    (
        "application/vnd.sun.xml.math",
        MimeExtensions {
            preferred: "sxm",
            all: &["sxm"],
        },
    ),
    (
        "application/vnd.sun.xml.writer",
        MimeExtensions {
            preferred: "sxw",
            all: &["sxw"],
        },
    ),
    (
        "application/vnd.sun.xml.writer.global",
        MimeExtensions {
            preferred: "sxg",
            all: &["sxg"],
        },
    ),
    (
        "application/vnd.sun.xml.writer.template",
        MimeExtensions {
            preferred: "stw",
            all: &["stw"],
        },
    ),
    (
        "application/vnd.sus-calendar",
        MimeExtensions {
            preferred: "sus",
            all: &["sus", "susp"],
        },
    ),
    (
        "application/vnd.svd",
        MimeExtensions {
            preferred: "svd",
            all: &["svd"],
        },
    ),
    (
        "application/vnd.symbian.install",
        MimeExtensions {
            preferred: "sis",
            all: &["sis", "sisx"],
        },
    ),
    (
        "application/vnd.syncml+xml",
        MimeExtensions {
            preferred: "xsm",
            all: &["xsm"],
        },
    ),
    (
        "application/vnd.syncml.dm+wbxml",
        MimeExtensions {
            preferred: "bdm",
            all: &["bdm"],
        },
    ),
    (
        "application/vnd.syncml.dm+xml",
        MimeExtensions {
            preferred: "xdm",
            all: &["xdm"],
        },
    ),
    (
        "application/vnd.syncml.dmddf+xml",
        MimeExtensions {
            preferred: "ddf",
            all: &["ddf"],
        },
    ),
    (
        "application/vnd.tao.intent-module-archive",
        MimeExtensions {
            preferred: "tao",
            all: &["tao"],
        },
    ),
    (
        "application/vnd.tcpdump.pcap",
        MimeExtensions {
            preferred: "pcap",
            all: &["pcap", "cap", "dmp"],
        },
    ),
    (
        "application/vnd.tmobile-livetv",
        MimeExtensions {
            preferred: "tmo",
            all: &["tmo"],
        },
    ),
    (
        "application/vnd.trid.tpt",
        MimeExtensions {
            preferred: "tpt",
            all: &["tpt"],
        },
    ),
    (
        "application/vnd.triscape.mxs",
        MimeExtensions {
            preferred: "mxs",
            all: &["mxs"],
        },
    ),
    (
        "application/vnd.trueapp",
        MimeExtensions {
            preferred: "tra",
            all: &["tra"],
        },
    ),
    (
        "application/vnd.ufdl",
        MimeExtensions {
            preferred: "ufd",
            all: &["ufd", "ufdl"],
        },
    ),
    (
        "application/vnd.uiq.theme",
        MimeExtensions {
            preferred: "utz",
            all: &["utz"],
        },
    ),
    (
        "application/vnd.umajin",
        MimeExtensions {
            preferred: "umj",
            all: &["umj"],
        },
    ),
    (
        "application/vnd.unity",
        MimeExtensions {
            preferred: "unityweb",
            all: &["unityweb"],
        },
    ),
    (
        "application/vnd.uoml+xml",
        MimeExtensions {
            preferred: "uoml",
            all: &["uoml", "uo"],
        },
    ),
    (
        "application/vnd.vcx",
        MimeExtensions {
            preferred: "vcx",
            all: &["vcx"],
        },
    ),
    (
        "application/vnd.visio",
        MimeExtensions {
            preferred: "vsd",
            all: &["vsd", "vst", "vss", "vsw", "vsdx", "vtx"],
        },
    ),
    (
        "application/vnd.visionary",
        MimeExtensions {
            preferred: "vis",
            all: &["vis"],
        },
    ),
    (
        "application/vnd.vsf",
        MimeExtensions {
            preferred: "vsf",
            all: &["vsf"],
        },
    ),
    (
        "application/vnd.wap.wbxml",
        MimeExtensions {
            preferred: "wbxml",
            all: &["wbxml"],
        },
    ),
    (
        "application/vnd.wap.wmlc",
        MimeExtensions {
            preferred: "wmlc",
            all: &["wmlc"],
        },
    ),
    (
        "application/vnd.wap.wmlscriptc",
        MimeExtensions {
            preferred: "wmlsc",
            all: &["wmlsc"],
        },
    ),
    (
        "application/vnd.webturbo",
        MimeExtensions {
            preferred: "wtb",
            all: &["wtb"],
        },
    ),
    (
        "application/vnd.wolfram.player",
        MimeExtensions {
            preferred: "nbp",
            all: &["nbp"],
        },
    ),
    (
        "application/vnd.wordperfect",
        MimeExtensions {
            preferred: "wpd",
            all: &["wpd"],
        },
    ),
    (
        "application/vnd.wqd",
        MimeExtensions {
            preferred: "wqd",
            all: &["wqd"],
        },
    ),
    (
        "application/vnd.wt.stf",
        MimeExtensions {
            preferred: "stf",
            all: &["stf"],
        },
    ),
    (
        "application/vnd.xara",
        MimeExtensions {
            preferred: "xar",
            all: &["xar"],
        },
    ),
    (
        "application/vnd.xfdl",
        MimeExtensions {
            preferred: "xfdl",
            all: &["xfdl"],
        },
    ),
    (
        "application/vnd.yamaha.hv-dic",
        MimeExtensions {
            preferred: "hvd",
            all: &["hvd"],
        },
    ),
    (
        "application/vnd.yamaha.hv-script",
        MimeExtensions {
            preferred: "hvs",
            all: &["hvs"],
        },
    ),
    (
        "application/vnd.yamaha.hv-voice",
        MimeExtensions {
            preferred: "hvp",
            all: &["hvp"],
        },
    ),
    (
        "application/vnd.yamaha.openscoreformat",
        MimeExtensions {
            preferred: "osf",
            all: &["osf"],
        },
    ),
    (
        "application/vnd.yamaha.openscoreformat.osfpvg+xml",
        MimeExtensions {
            preferred: "osfpvg",
            all: &["osfpvg"],
        },
    ),
    (
        "application/vnd.yamaha.smaf-audio",
        MimeExtensions {
            preferred: "saf",
            all: &["saf"],
        },
    ),
    (
        "application/vnd.yamaha.smaf-phrase",
        MimeExtensions {
            preferred: "spf",
            all: &["spf"],
        },
    ),
    (
        "application/vnd.yellowriver-custom-menu",
        MimeExtensions {
            preferred: "cmp",
            all: &["cmp"],
        },
    ),
    (
        "application/vnd.zul",
        MimeExtensions {
            preferred: "zir",
            all: &["zir", "zirz"],
        },
    ),
    (
        "application/vnd.zzazz.deck+xml",
        MimeExtensions {
            preferred: "zaz",
            all: &["zaz"],
        },
    ),
    (
        "application/voicexml+xml",
        MimeExtensions {
            preferred: "vxml",
            all: &["vxml"],
        },
    ),
    (
        "application/wasm",
        MimeExtensions {
            preferred: "wasm",
            all: &["wasm"],
        },
    ),
    (
        "application/watcherinfo+xml",
        MimeExtensions {
            preferred: "wif",
            all: &["wif"],
        },
    ),
    (
        "application/widget",
        MimeExtensions {
            preferred: "wgt",
            all: &["wgt"],
        },
    ),
    (
        "application/winhlp",
        MimeExtensions {
            preferred: "hlp",
            all: &["hlp"],
        },
    ),
    (
        "application/wsdl+xml",
        MimeExtensions {
            preferred: "wsdl",
            all: &["wsdl"],
        },
    ),
    (
        "application/wspolicy+xml",
        MimeExtensions {
            preferred: "wspolicy",
            all: &["wspolicy"],
        },
    ),
    (
        "application/x-7z-compressed",
        MimeExtensions {
            preferred: "7z",
            all: &["7z"],
        },
    ),
    (
        "application/x-abiword",
        MimeExtensions {
            preferred: "abw",
            all: &["abw"],
        },
    ),
    (
        "application/x-ace-compressed",
        MimeExtensions {
            preferred: "ace",
            all: &["ace"],
        },
    ),
    (
        "application/x-apple-diskimage",
        MimeExtensions {
            preferred: "dmg",
            all: &["dmg"],
        },
    ),
    (
        "application/x-arj",
        MimeExtensions {
            preferred: "arj",
            all: &["arj"],
        },
    ),
    (
        "application/x-authorware-bin",
        MimeExtensions {
            preferred: "aab",
            all: &["aab", "x32", "u32", "vox"],
        },
    ),
    (
        "application/x-authorware-map",
        MimeExtensions {
            preferred: "aam",
            all: &["aam"],
        },
    ),
    (
        "application/x-authorware-seg",
        MimeExtensions {
            preferred: "aas",
            all: &["aas"],
        },
    ),
    (
        "application/x-bcpio",
        MimeExtensions {
            preferred: "bcpio",
            all: &["bcpio"],
        },
    ),
    (
        "application/x-bdoc",
        MimeExtensions {
            preferred: "bdoc",
            all: &["bdoc"],
        },
    ),
    (
        "application/x-bittorrent",
        MimeExtensions {
            preferred: "torrent",
            all: &["torrent"],
        },
    ),
    (
        "application/x-blender",
        MimeExtensions {
            preferred: "blend",
            all: &["blend"],
        },
    ),
    (
        "application/x-blorb",
        MimeExtensions {
            preferred: "blb",
            all: &["blb", "blorb"],
        },
    ),
    (
        "application/x-bzip",
        MimeExtensions {
            preferred: "bz",
            all: &["bz"],
        },
    ),
    (
        "application/x-bzip2",
        MimeExtensions {
            preferred: "bz2",
            all: &["bz2", "boz"],
        },
    ),
    (
        "application/x-cbr",
        MimeExtensions {
            preferred: "cbr",
            all: &["cbr", "cba", "cbt", "cbz", "cb7"],
        },
    ),
    (
        "application/x-cdlink",
        MimeExtensions {
            preferred: "vcd",
            all: &["vcd"],
        },
    ),
    (
        "application/x-cfs-compressed",
        MimeExtensions {
            preferred: "cfs",
            all: &["cfs"],
        },
    ),
    (
        "application/x-chat",
        MimeExtensions {
            preferred: "chat",
            all: &["chat"],
        },
    ),
    (
        "application/x-chess-pgn",
        MimeExtensions {
            preferred: "pgn",
            all: &["pgn"],
        },
    ),
    (
        "application/x-chrome-extension",
        MimeExtensions {
            preferred: "crx",
            all: &["crx"],
        },
    ),
    (
        "application/x-cocoa",
        MimeExtensions {
            preferred: "cco",
            all: &["cco"],
        },
    ),
    (
        "application/x-compressed",
        MimeExtensions {
            preferred: "rar",
            all: &["rar"],
        },
    ),
    (
        "application/x-conference",
        MimeExtensions {
            preferred: "nsc",
            all: &["nsc"],
        },
    ),
    (
        "application/x-cpio",
        MimeExtensions {
            preferred: "cpio",
            all: &["cpio"],
        },
    ),
    (
        "application/x-csh",
        MimeExtensions {
            preferred: "csh",
            all: &["csh"],
        },
    ),
    (
        "application/x-debian-package",
        MimeExtensions {
            preferred: "deb",
            all: &["deb", "udeb"],
        },
    ),
    (
        "application/x-dgc-compressed",
        MimeExtensions {
            preferred: "dgc",
            all: &["dgc"],
        },
    ),
    (
        "application/x-director",
        MimeExtensions {
            preferred: "dir",
            all: &[
                "dir", "dcr", "dxr", "cst", "cct", "cxt", "w3d", "fgd", "swa",
            ],
        },
    ),
    (
        "application/x-doom",
        MimeExtensions {
            preferred: "wad",
            all: &["wad"],
        },
    ),
    (
        "application/x-dtbncx+xml",
        MimeExtensions {
            preferred: "ncx",
            all: &["ncx"],
        },
    ),
    (
        "application/x-dtbook+xml",
        MimeExtensions {
            preferred: "dtb",
            all: &["dtb"],
        },
    ),
    (
        "application/x-dtbresource+xml",
        MimeExtensions {
            preferred: "res",
            all: &["res"],
        },
    ),
    (
        "application/x-dvi",
        MimeExtensions {
            preferred: "dvi",
            all: &["dvi"],
        },
    ),
    (
        "application/x-envoy",
        MimeExtensions {
            preferred: "evy",
            all: &["evy"],
        },
    ),
    (
        "application/x-eva",
        MimeExtensions {
            preferred: "eva",
            all: &["eva"],
        },
    ),
    (
        "application/x-font-bdf",
        MimeExtensions {
            preferred: "bdf",
            all: &["bdf"],
        },
    ),
    (
        "application/x-font-ghostscript",
        MimeExtensions {
            preferred: "gsf",
            all: &["gsf"],
        },
    ),
    (
        "application/x-font-linux-psf",
        MimeExtensions {
            preferred: "psf",
            all: &["psf"],
        },
    ),
    (
        "application/x-font-pcf",
        MimeExtensions {
            preferred: "pcf",
            all: &["pcf"],
        },
    ),
    (
        "application/x-font-snf",
        MimeExtensions {
            preferred: "snf",
            all: &["snf"],
        },
    ),
    (
        "application/x-font-type1",
        MimeExtensions {
            preferred: "pfa",
            all: &["pfa", "pfb", "pfm", "afm"],
        },
    ),
    (
        "application/x-freearc",
        MimeExtensions {
            preferred: "arc",
            all: &["arc"],
        },
    ),
    (
        "application/x-futuresplash",
        MimeExtensions {
            preferred: "spl",
            all: &["spl"],
        },
    ),
    (
        "application/x-gca-compressed",
        MimeExtensions {
            preferred: "gca",
            all: &["gca"],
        },
    ),
    (
        "application/x-glulx",
        MimeExtensions {
            preferred: "ulx",
            all: &["ulx"],
        },
    ),
    (
        "application/x-gnumeric",
        MimeExtensions {
            preferred: "gnumeric",
            all: &["gnumeric"],
        },
    ),
    (
        "application/x-gramps-xml",
        MimeExtensions {
            preferred: "gramps",
            all: &["gramps"],
        },
    ),
    (
        "application/x-gtar",
        MimeExtensions {
            preferred: "gtar",
            all: &["gtar"],
        },
    ),
    (
        "application/x-hdf",
        MimeExtensions {
            preferred: "hdf",
            all: &["hdf"],
        },
    ),
    (
        "application/x-httpd-php",
        MimeExtensions {
            preferred: "php",
            all: &["php"],
        },
    ),
    (
        "application/x-install-instructions",
        MimeExtensions {
            preferred: "install",
            all: &["install"],
        },
    ),
    (
        "application/x-ipynb+json",
        MimeExtensions {
            preferred: "ipynb",
            all: &["ipynb"],
        },
    ),
    (
        "application/x-iso9660-image",
        MimeExtensions {
            preferred: "iso",
            all: &["iso"],
        },
    ),
    (
        "application/x-iwork-keynote-sffkey",
        MimeExtensions {
            preferred: "key",
            all: &["key"],
        },
    ),
    (
        "application/x-iwork-numbers-sffnumbers",
        MimeExtensions {
            preferred: "numbers",
            all: &["numbers"],
        },
    ),
    (
        "application/x-iwork-pages-sffpages",
        MimeExtensions {
            preferred: "pages",
            all: &["pages"],
        },
    ),
    (
        "application/x-java-archive-diff",
        MimeExtensions {
            preferred: "jardiff",
            all: &["jardiff"],
        },
    ),
    (
        "application/x-java-jnlp-file",
        MimeExtensions {
            preferred: "jnlp",
            all: &["jnlp"],
        },
    ),
    (
        "application/x-keepass2",
        MimeExtensions {
            preferred: "kdbx",
            all: &["kdbx"],
        },
    ),
    (
        "application/x-latex",
        MimeExtensions {
            preferred: "latex",
            all: &["latex"],
        },
    ),
    (
        "application/x-lua-bytecode",
        MimeExtensions {
            preferred: "luac",
            all: &["luac"],
        },
    ),
    (
        "application/x-lzh-compressed",
        MimeExtensions {
            preferred: "lzh",
            all: &["lzh", "lha"],
        },
    ),
    (
        "application/x-makeself",
        MimeExtensions {
            preferred: "run",
            all: &["run"],
        },
    ),
    (
        "application/x-mie",
        MimeExtensions {
            preferred: "mie",
            all: &["mie"],
        },
    ),
    (
        "application/x-mobipocket-ebook",
        MimeExtensions {
            preferred: "prc",
            all: &["prc", "mobi"],
        },
    ),
    (
        "application/x-ms-application",
        MimeExtensions {
            preferred: "application",
            all: &["application"],
        },
    ),
    (
        "application/x-ms-shortcut",
        MimeExtensions {
            preferred: "lnk",
            all: &["lnk"],
        },
    ),
    (
        "application/x-ms-wmd",
        MimeExtensions {
            preferred: "wmd",
            all: &["wmd"],
        },
    ),
    (
        "application/x-ms-wmz",
        MimeExtensions {
            preferred: "wmz",
            all: &["wmz"],
        },
    ),
    (
        "application/x-ms-xbap",
        MimeExtensions {
            preferred: "xbap",
            all: &["xbap"],
        },
    ),
    (
        "application/x-msaccess",
        MimeExtensions {
            preferred: "mdb",
            all: &["mdb"],
        },
    ),
    (
        "application/x-msbinder",
        MimeExtensions {
            preferred: "obd",
            all: &["obd"],
        },
    ),
    (
        "application/x-mscardfile",
        MimeExtensions {
            preferred: "crd",
            all: &["crd"],
        },
    ),
    (
        "application/x-msclip",
        MimeExtensions {
            preferred: "clp",
            all: &["clp"],
        },
    ),
    (
        "application/x-msdos-program",
        MimeExtensions {
            preferred: "exe",
            all: &["exe"],
        },
    ),
    (
        "application/x-msdownload",
        MimeExtensions {
            preferred: "exe",
            all: &["exe", "dll", "com", "bat", "msi"],
        },
    ),
    (
        "application/x-msmediaview",
        MimeExtensions {
            preferred: "mvb",
            all: &["mvb", "m13", "m14"],
        },
    ),
    (
        "application/x-msmetafile",
        MimeExtensions {
            preferred: "wmf",
            all: &["wmf", "wmz", "emf", "emz"],
        },
    ),
    (
        "application/x-msmoney",
        MimeExtensions {
            preferred: "mny",
            all: &["mny"],
        },
    ),
    (
        "application/x-mspublisher",
        MimeExtensions {
            preferred: "pub",
            all: &["pub"],
        },
    ),
    (
        "application/x-msschedule",
        MimeExtensions {
            preferred: "scd",
            all: &["scd"],
        },
    ),
    (
        "application/x-msterminal",
        MimeExtensions {
            preferred: "trm",
            all: &["trm"],
        },
    ),
    (
        "application/x-mswrite",
        MimeExtensions {
            preferred: "wri",
            all: &["wri"],
        },
    ),
    (
        "application/x-netcdf",
        MimeExtensions {
            preferred: "nc",
            all: &["nc", "cdf"],
        },
    ),
    (
        "application/x-ns-proxy-autoconfig",
        MimeExtensions {
            preferred: "pac",
            all: &["pac"],
        },
    ),
    (
        "application/x-nzb",
        MimeExtensions {
            preferred: "nzb",
            all: &["nzb"],
        },
    ),
    (
        "application/x-perl",
        MimeExtensions {
            preferred: "pl",
            all: &["pl", "pm"],
        },
    ),
    (
        "application/x-pilot",
        MimeExtensions {
            preferred: "prc",
            all: &["prc", "pdb"],
        },
    ),
    (
        "application/x-pkcs12",
        MimeExtensions {
            preferred: "p12",
            all: &["p12", "pfx"],
        },
    ),
    (
        "application/x-pkcs7-certificates",
        MimeExtensions {
            preferred: "p7b",
            all: &["p7b", "spc"],
        },
    ),
    (
        "application/x-pkcs7-certreqresp",
        MimeExtensions {
            preferred: "p7r",
            all: &["p7r"],
        },
    ),
    (
        "application/x-rar-compressed",
        MimeExtensions {
            preferred: "rar",
            all: &["rar"],
        },
    ),
    (
        "application/x-redhat-package-manager",
        MimeExtensions {
            preferred: "rpm",
            all: &["rpm"],
        },
    ),
    (
        "application/x-research-info-systems",
        MimeExtensions {
            preferred: "ris",
            all: &["ris"],
        },
    ),
    (
        "application/x-sea",
        MimeExtensions {
            preferred: "sea",
            all: &["sea"],
        },
    ),
    (
        "application/x-sh",
        MimeExtensions {
            preferred: "sh",
            all: &["sh"],
        },
    ),
    (
        "application/x-shar",
        MimeExtensions {
            preferred: "shar",
            all: &["shar"],
        },
    ),
    (
        "application/x-shockwave-flash",
        MimeExtensions {
            preferred: "swf",
            all: &["swf"],
        },
    ),
    (
        "application/x-silverlight-app",
        MimeExtensions {
            preferred: "xap",
            all: &["xap"],
        },
    ),
    (
        "application/x-sql",
        MimeExtensions {
            preferred: "sql",
            all: &["sql"],
        },
    ),
    (
        "application/x-stuffit",
        MimeExtensions {
            preferred: "sit",
            all: &["sit"],
        },
    ),
    (
        "application/x-stuffitx",
        MimeExtensions {
            preferred: "sitx",
            all: &["sitx"],
        },
    ),
    (
        "application/x-subrip",
        MimeExtensions {
            preferred: "srt",
            all: &["srt"],
        },
    ),
    (
        "application/x-sv4cpio",
        MimeExtensions {
            preferred: "sv4cpio",
            all: &["sv4cpio"],
        },
    ),
    (
        "application/x-sv4crc",
        MimeExtensions {
            preferred: "sv4crc",
            all: &["sv4crc"],
        },
    ),
    (
        "application/x-t3vm-image",
        MimeExtensions {
            preferred: "t3",
            all: &["t3"],
        },
    ),
    (
        "application/x-tads",
        MimeExtensions {
            preferred: "gam",
            all: &["gam"],
        },
    ),
    (
        "application/x-tar",
        MimeExtensions {
            preferred: "tar",
            all: &["tar"],
        },
    ),
    (
        "application/x-tcl",
        MimeExtensions {
            preferred: "tcl",
            all: &["tcl", "tk"],
        },
    ),
    (
        "application/x-tex",
        MimeExtensions {
            preferred: "tex",
            all: &["tex"],
        },
    ),
    (
        "application/x-tex-tfm",
        MimeExtensions {
            preferred: "tfm",
            all: &["tfm"],
        },
    ),
    (
        "application/x-texinfo",
        MimeExtensions {
            preferred: "texinfo",
            all: &["texinfo", "texi"],
        },
    ),
    (
        "application/x-tgif",
        MimeExtensions {
            preferred: "obj",
            all: &["obj"],
        },
    ),
    (
        "application/x-ustar",
        MimeExtensions {
            preferred: "ustar",
            all: &["ustar"],
        },
    ),
    (
        "application/x-virtualbox-hdd",
        MimeExtensions {
            preferred: "hdd",
            all: &["hdd"],
        },
    ),
    (
        "application/x-virtualbox-ova",
        MimeExtensions {
            preferred: "ova",
            all: &["ova"],
        },
    ),
    (
        "application/x-virtualbox-ovf",
        MimeExtensions {
            preferred: "ovf",
            all: &["ovf"],
        },
    ),
    (
        "application/x-virtualbox-vbox",
        MimeExtensions {
            preferred: "vbox",
            all: &["vbox"],
        },
    ),
    (
        "application/x-virtualbox-vbox-extpack",
        MimeExtensions {
            preferred: "vbox-extpack",
            all: &["vbox-extpack"],
        },
    ),
    (
        "application/x-virtualbox-vdi",
        MimeExtensions {
            preferred: "vdi",
            all: &["vdi"],
        },
    ),
    (
        "application/x-virtualbox-vhd",
        MimeExtensions {
            preferred: "vhd",
            all: &["vhd"],
        },
    ),
    (
        "application/x-virtualbox-vmdk",
        MimeExtensions {
            preferred: "vmdk",
            all: &["vmdk"],
        },
    ),
    (
        "application/x-wais-source",
        MimeExtensions {
            preferred: "src",
            all: &["src"],
        },
    ),
    (
        "application/x-web-app-manifest+json",
        MimeExtensions {
            preferred: "webapp",
            all: &["webapp"],
        },
    ),
    (
        "application/x-x509-ca-cert",
        MimeExtensions {
            preferred: "der",
            all: &["der", "crt", "pem"],
        },
    ),
    (
        "application/x-xfig",
        MimeExtensions {
            preferred: "fig",
            all: &["fig"],
        },
    ),
    (
        "application/x-xliff+xml",
        MimeExtensions {
            preferred: "xlf",
            all: &["xlf"],
        },
    ),
    (
        "application/x-xpinstall",
        MimeExtensions {
            preferred: "xpi",
            all: &["xpi"],
        },
    ),
    (
        "application/x-xz",
        MimeExtensions {
            preferred: "xz",
            all: &["xz"],
        },
    ),
    (
        "application/x-zip-compressed",
        MimeExtensions {
            preferred: "zip",
            all: &["zip"],
        },
    ),
    (
        "application/x-zmachine",
        MimeExtensions {
            preferred: "z1",
            all: &["z1", "z2", "z3", "z4", "z5", "z6", "z7", "z8"],
        },
    ),
    (
        "application/xaml+xml",
        MimeExtensions {
            preferred: "xaml",
            all: &["xaml"],
        },
    ),
    (
        "application/xcap-att+xml",
        MimeExtensions {
            preferred: "xav",
            all: &["xav"],
        },
    ),
    (
        "application/xcap-caps+xml",
        MimeExtensions {
            preferred: "xca",
            all: &["xca"],
        },
    ),
    (
        "application/xcap-diff+xml",
        MimeExtensions {
            preferred: "xdf",
            all: &["xdf"],
        },
    ),
    (
        "application/xcap-el+xml",
        MimeExtensions {
            preferred: "xel",
            all: &["xel"],
        },
    ),
    (
        "application/xcap-ns+xml",
        MimeExtensions {
            preferred: "xns",
            all: &["xns"],
        },
    ),
    (
        "application/xenc+xml",
        MimeExtensions {
            preferred: "xenc",
            all: &["xenc"],
        },
    ),
    (
        "application/xfdf",
        MimeExtensions {
            preferred: "xfdf",
            all: &["xfdf"],
        },
    ),
    (
        "application/xhtml+xml",
        MimeExtensions {
            preferred: "xhtml",
            all: &["xhtml", "xht"],
        },
    ),
    (
        "application/xliff+xml",
        MimeExtensions {
            preferred: "xlf",
            all: &["xlf"],
        },
    ),
    (
        "application/xml",
        MimeExtensions {
            preferred: "xml",
            all: &["xml", "xsl", "xsd", "rng"],
        },
    ),
    (
        "application/xml-dtd",
        MimeExtensions {
            preferred: "dtd",
            all: &["dtd"],
        },
    ),
    (
        "application/xop+xml",
        MimeExtensions {
            preferred: "xop",
            all: &["xop"],
        },
    ),
    (
        "application/xproc+xml",
        MimeExtensions {
            preferred: "xpl",
            all: &["xpl"],
        },
    ),
    (
        "application/xslt+xml",
        MimeExtensions {
            preferred: "xsl",
            all: &["xsl", "xslt"],
        },
    ),
    (
        "application/xspf+xml",
        MimeExtensions {
            preferred: "xspf",
            all: &["xspf"],
        },
    ),
    (
        "application/xv+xml",
        MimeExtensions {
            preferred: "mxml",
            all: &["mxml", "xhvml", "xvml", "xvm"],
        },
    ),
    (
        "application/yang",
        MimeExtensions {
            preferred: "yang",
            all: &["yang"],
        },
    ),
    (
        "application/yin+xml",
        MimeExtensions {
            preferred: "yin",
            all: &["yin"],
        },
    ),
    (
        "application/zip",
        MimeExtensions {
            preferred: "zip",
            all: &["zip"],
        },
    ),
    (
        "application/zip+dotlottie",
        MimeExtensions {
            preferred: "lottie",
            all: &["lottie"],
        },
    ),
    (
        "audio/3gpp",
        MimeExtensions {
            preferred: "3gpp",
            all: &["3gpp"],
        },
    ),
    (
        "audio/aac",
        MimeExtensions {
            preferred: "adts",
            all: &["adts", "aac"],
        },
    ),
    (
        "audio/adpcm",
        MimeExtensions {
            preferred: "adp",
            all: &["adp"],
        },
    ),
    (
        "audio/amr",
        MimeExtensions {
            preferred: "amr",
            all: &["amr"],
        },
    ),
    (
        "audio/basic",
        MimeExtensions {
            preferred: "au",
            all: &["au", "snd"],
        },
    ),
    (
        "audio/midi",
        MimeExtensions {
            preferred: "mid",
            all: &["mid", "midi", "kar", "rmi"],
        },
    ),
    (
        "audio/mobile-xmf",
        MimeExtensions {
            preferred: "mxmf",
            all: &["mxmf"],
        },
    ),
    (
        "audio/mp3",
        MimeExtensions {
            preferred: "mp3",
            all: &["mp3"],
        },
    ),
    (
        "audio/mp4",
        MimeExtensions {
            preferred: "m4a",
            all: &["m4a", "mp4a", "m4b"],
        },
    ),
    (
        "audio/mpeg",
        MimeExtensions {
            preferred: "mpga",
            all: &["mpga", "mp2", "mp2a", "mp3", "m2a", "m3a"],
        },
    ),
    (
        "audio/ogg",
        MimeExtensions {
            preferred: "oga",
            all: &["oga", "ogg", "spx", "opus"],
        },
    ),
    (
        "audio/s3m",
        MimeExtensions {
            preferred: "s3m",
            all: &["s3m"],
        },
    ),
    (
        "audio/silk",
        MimeExtensions {
            preferred: "sil",
            all: &["sil"],
        },
    ),
    (
        "audio/vnd.dece.audio",
        MimeExtensions {
            preferred: "uva",
            all: &["uva", "uvva"],
        },
    ),
    (
        "audio/vnd.digital-winds",
        MimeExtensions {
            preferred: "eol",
            all: &["eol"],
        },
    ),
    (
        "audio/vnd.dra",
        MimeExtensions {
            preferred: "dra",
            all: &["dra"],
        },
    ),
    (
        "audio/vnd.dts",
        MimeExtensions {
            preferred: "dts",
            all: &["dts"],
        },
    ),
    (
        "audio/vnd.dts.hd",
        MimeExtensions {
            preferred: "dtshd",
            all: &["dtshd"],
        },
    ),
    (
        "audio/vnd.lucent.voice",
        MimeExtensions {
            preferred: "lvp",
            all: &["lvp"],
        },
    ),
    (
        "audio/vnd.ms-playready.media.pya",
        MimeExtensions {
            preferred: "pya",
            all: &["pya"],
        },
    ),
    (
        "audio/vnd.nuera.ecelp4800",
        MimeExtensions {
            preferred: "ecelp4800",
            all: &["ecelp4800"],
        },
    ),
    (
        "audio/vnd.nuera.ecelp7470",
        MimeExtensions {
            preferred: "ecelp7470",
            all: &["ecelp7470"],
        },
    ),
    (
        "audio/vnd.nuera.ecelp9600",
        MimeExtensions {
            preferred: "ecelp9600",
            all: &["ecelp9600"],
        },
    ),
    (
        "audio/vnd.rip",
        MimeExtensions {
            preferred: "rip",
            all: &["rip"],
        },
    ),
    (
        "audio/wav",
        MimeExtensions {
            preferred: "wav",
            all: &["wav"],
        },
    ),
    (
        "audio/wave",
        MimeExtensions {
            preferred: "wav",
            all: &["wav"],
        },
    ),
    (
        "audio/webm",
        MimeExtensions {
            preferred: "weba",
            all: &["weba"],
        },
    ),
    (
        "audio/x-aac",
        MimeExtensions {
            preferred: "aac",
            all: &["aac"],
        },
    ),
    (
        "audio/x-aiff",
        MimeExtensions {
            preferred: "aif",
            all: &["aif", "aiff", "aifc"],
        },
    ),
    (
        "audio/x-caf",
        MimeExtensions {
            preferred: "caf",
            all: &["caf"],
        },
    ),
    (
        "audio/x-flac",
        MimeExtensions {
            preferred: "flac",
            all: &["flac"],
        },
    ),
    (
        "audio/x-m4a",
        MimeExtensions {
            preferred: "m4a",
            all: &["m4a"],
        },
    ),
    (
        "audio/x-matroska",
        MimeExtensions {
            preferred: "mka",
            all: &["mka"],
        },
    ),
    (
        "audio/x-mpegurl",
        MimeExtensions {
            preferred: "m3u",
            all: &["m3u"],
        },
    ),
    (
        "audio/x-ms-wax",
        MimeExtensions {
            preferred: "wax",
            all: &["wax"],
        },
    ),
    (
        "audio/x-ms-wma",
        MimeExtensions {
            preferred: "wma",
            all: &["wma"],
        },
    ),
    (
        "audio/x-pn-realaudio",
        MimeExtensions {
            preferred: "ram",
            all: &["ram", "ra"],
        },
    ),
    (
        "audio/x-pn-realaudio-plugin",
        MimeExtensions {
            preferred: "rmp",
            all: &["rmp"],
        },
    ),
    (
        "audio/x-realaudio",
        MimeExtensions {
            preferred: "ra",
            all: &["ra"],
        },
    ),
    (
        "audio/x-wav",
        MimeExtensions {
            preferred: "wav",
            all: &["wav"],
        },
    ),
    (
        "audio/xm",
        MimeExtensions {
            preferred: "xm",
            all: &["xm"],
        },
    ),
    (
        "chemical/x-cdx",
        MimeExtensions {
            preferred: "cdx",
            all: &["cdx"],
        },
    ),
    (
        "chemical/x-cif",
        MimeExtensions {
            preferred: "cif",
            all: &["cif"],
        },
    ),
    (
        "chemical/x-cmdf",
        MimeExtensions {
            preferred: "cmdf",
            all: &["cmdf"],
        },
    ),
    (
        "chemical/x-cml",
        MimeExtensions {
            preferred: "cml",
            all: &["cml"],
        },
    ),
    (
        "chemical/x-csml",
        MimeExtensions {
            preferred: "csml",
            all: &["csml"],
        },
    ),
    (
        "chemical/x-xyz",
        MimeExtensions {
            preferred: "xyz",
            all: &["xyz"],
        },
    ),
    (
        "font/collection",
        MimeExtensions {
            preferred: "ttc",
            all: &["ttc"],
        },
    ),
    (
        "font/otf",
        MimeExtensions {
            preferred: "otf",
            all: &["otf"],
        },
    ),
    (
        "font/ttf",
        MimeExtensions {
            preferred: "ttf",
            all: &["ttf"],
        },
    ),
    (
        "font/woff",
        MimeExtensions {
            preferred: "woff",
            all: &["woff"],
        },
    ),
    (
        "font/woff2",
        MimeExtensions {
            preferred: "woff2",
            all: &["woff2"],
        },
    ),
    (
        "image/aces",
        MimeExtensions {
            preferred: "exr",
            all: &["exr"],
        },
    ),
    (
        "image/apng",
        MimeExtensions {
            preferred: "apng",
            all: &["apng"],
        },
    ),
    (
        "image/avci",
        MimeExtensions {
            preferred: "avci",
            all: &["avci"],
        },
    ),
    (
        "image/avcs",
        MimeExtensions {
            preferred: "avcs",
            all: &["avcs"],
        },
    ),
    (
        "image/avif",
        MimeExtensions {
            preferred: "avif",
            all: &["avif"],
        },
    ),
    (
        "image/bmp",
        MimeExtensions {
            preferred: "bmp",
            all: &["bmp", "dib"],
        },
    ),
    (
        "image/cgm",
        MimeExtensions {
            preferred: "cgm",
            all: &["cgm"],
        },
    ),
    (
        "image/dicom-rle",
        MimeExtensions {
            preferred: "drle",
            all: &["drle"],
        },
    ),
    (
        "image/dpx",
        MimeExtensions {
            preferred: "dpx",
            all: &["dpx"],
        },
    ),
    (
        "image/emf",
        MimeExtensions {
            preferred: "emf",
            all: &["emf"],
        },
    ),
    (
        "image/fits",
        MimeExtensions {
            preferred: "fits",
            all: &["fits"],
        },
    ),
    (
        "image/g3fax",
        MimeExtensions {
            preferred: "g3",
            all: &["g3"],
        },
    ),
    (
        "image/gif",
        MimeExtensions {
            preferred: "gif",
            all: &["gif"],
        },
    ),
    (
        "image/heic",
        MimeExtensions {
            preferred: "heic",
            all: &["heic"],
        },
    ),
    (
        "image/heic-sequence",
        MimeExtensions {
            preferred: "heics",
            all: &["heics"],
        },
    ),
    (
        "image/heif",
        MimeExtensions {
            preferred: "heif",
            all: &["heif"],
        },
    ),
    (
        "image/heif-sequence",
        MimeExtensions {
            preferred: "heifs",
            all: &["heifs"],
        },
    ),
    (
        "image/hej2k",
        MimeExtensions {
            preferred: "hej2",
            all: &["hej2"],
        },
    ),
    (
        "image/ief",
        MimeExtensions {
            preferred: "ief",
            all: &["ief"],
        },
    ),
    (
        "image/jaii",
        MimeExtensions {
            preferred: "jaii",
            all: &["jaii"],
        },
    ),
    (
        "image/jais",
        MimeExtensions {
            preferred: "jais",
            all: &["jais"],
        },
    ),
    (
        "image/jls",
        MimeExtensions {
            preferred: "jls",
            all: &["jls"],
        },
    ),
    (
        "image/jp2",
        MimeExtensions {
            preferred: "jp2",
            all: &["jp2", "jpg2"],
        },
    ),
    (
        "image/jpeg",
        MimeExtensions {
            preferred: "jpg",
            all: &["jpg", "jpeg", "jpe"],
        },
    ),
    (
        "image/jph",
        MimeExtensions {
            preferred: "jph",
            all: &["jph"],
        },
    ),
    (
        "image/jphc",
        MimeExtensions {
            preferred: "jhc",
            all: &["jhc"],
        },
    ),
    (
        "image/jpm",
        MimeExtensions {
            preferred: "jpm",
            all: &["jpm", "jpgm"],
        },
    ),
    (
        "image/jpx",
        MimeExtensions {
            preferred: "jpx",
            all: &["jpx", "jpf"],
        },
    ),
    (
        "image/jxl",
        MimeExtensions {
            preferred: "jxl",
            all: &["jxl"],
        },
    ),
    (
        "image/jxr",
        MimeExtensions {
            preferred: "jxr",
            all: &["jxr"],
        },
    ),
    (
        "image/jxra",
        MimeExtensions {
            preferred: "jxra",
            all: &["jxra"],
        },
    ),
    (
        "image/jxrs",
        MimeExtensions {
            preferred: "jxrs",
            all: &["jxrs"],
        },
    ),
    (
        "image/jxs",
        MimeExtensions {
            preferred: "jxs",
            all: &["jxs"],
        },
    ),
    (
        "image/jxsc",
        MimeExtensions {
            preferred: "jxsc",
            all: &["jxsc"],
        },
    ),
    (
        "image/jxsi",
        MimeExtensions {
            preferred: "jxsi",
            all: &["jxsi"],
        },
    ),
    (
        "image/jxss",
        MimeExtensions {
            preferred: "jxss",
            all: &["jxss"],
        },
    ),
    (
        "image/ktx",
        MimeExtensions {
            preferred: "ktx",
            all: &["ktx"],
        },
    ),
    (
        "image/ktx2",
        MimeExtensions {
            preferred: "ktx2",
            all: &["ktx2"],
        },
    ),
    (
        "image/pjpeg",
        MimeExtensions {
            preferred: "jfif",
            all: &["jfif"],
        },
    ),
    (
        "image/png",
        MimeExtensions {
            preferred: "png",
            all: &["png"],
        },
    ),
    (
        "image/prs.btif",
        MimeExtensions {
            preferred: "btif",
            all: &["btif", "btf"],
        },
    ),
    (
        "image/prs.pti",
        MimeExtensions {
            preferred: "pti",
            all: &["pti"],
        },
    ),
    (
        "image/sgi",
        MimeExtensions {
            preferred: "sgi",
            all: &["sgi"],
        },
    ),
    (
        "image/svg+xml",
        MimeExtensions {
            preferred: "svg",
            all: &["svg", "svgz"],
        },
    ),
    (
        "image/t38",
        MimeExtensions {
            preferred: "t38",
            all: &["t38"],
        },
    ),
    (
        "image/tiff",
        MimeExtensions {
            preferred: "tif",
            all: &["tif", "tiff"],
        },
    ),
    (
        "image/tiff-fx",
        MimeExtensions {
            preferred: "tfx",
            all: &["tfx"],
        },
    ),
    (
        "image/vnd.adobe.photoshop",
        MimeExtensions {
            preferred: "psd",
            all: &["psd"],
        },
    ),
    (
        "image/vnd.airzip.accelerator.azv",
        MimeExtensions {
            preferred: "azv",
            all: &["azv"],
        },
    ),
    (
        "image/vnd.blockfact.facti",
        MimeExtensions {
            preferred: "facti",
            all: &["facti"],
        },
    ),
    (
        "image/vnd.dece.graphic",
        MimeExtensions {
            preferred: "uvi",
            all: &["uvi", "uvvi", "uvg", "uvvg"],
        },
    ),
    (
        "image/vnd.djvu",
        MimeExtensions {
            preferred: "djvu",
            all: &["djvu", "djv"],
        },
    ),
    (
        "image/vnd.dvb.subtitle",
        MimeExtensions {
            preferred: "sub",
            all: &["sub"],
        },
    ),
    (
        "image/vnd.dwg",
        MimeExtensions {
            preferred: "dwg",
            all: &["dwg"],
        },
    ),
    (
        "image/vnd.dxf",
        MimeExtensions {
            preferred: "dxf",
            all: &["dxf"],
        },
    ),
    (
        "image/vnd.fastbidsheet",
        MimeExtensions {
            preferred: "fbs",
            all: &["fbs"],
        },
    ),
    (
        "image/vnd.fpx",
        MimeExtensions {
            preferred: "fpx",
            all: &["fpx"],
        },
    ),
    (
        "image/vnd.fst",
        MimeExtensions {
            preferred: "fst",
            all: &["fst"],
        },
    ),
    (
        "image/vnd.fujixerox.edmics-mmr",
        MimeExtensions {
            preferred: "mmr",
            all: &["mmr"],
        },
    ),
    (
        "image/vnd.fujixerox.edmics-rlc",
        MimeExtensions {
            preferred: "rlc",
            all: &["rlc"],
        },
    ),
    (
        "image/vnd.microsoft.icon",
        MimeExtensions {
            preferred: "ico",
            all: &["ico"],
        },
    ),
    (
        "image/vnd.ms-dds",
        MimeExtensions {
            preferred: "dds",
            all: &["dds"],
        },
    ),
    (
        "image/vnd.ms-modi",
        MimeExtensions {
            preferred: "mdi",
            all: &["mdi"],
        },
    ),
    (
        "image/vnd.ms-photo",
        MimeExtensions {
            preferred: "wdp",
            all: &["wdp"],
        },
    ),
    (
        "image/vnd.net-fpx",
        MimeExtensions {
            preferred: "npx",
            all: &["npx"],
        },
    ),
    (
        "image/vnd.pco.b16",
        MimeExtensions {
            preferred: "b16",
            all: &["b16"],
        },
    ),
    (
        "image/vnd.tencent.tap",
        MimeExtensions {
            preferred: "tap",
            all: &["tap"],
        },
    ),
    (
        "image/vnd.valve.source.texture",
        MimeExtensions {
            preferred: "vtf",
            all: &["vtf"],
        },
    ),
    (
        "image/vnd.wap.wbmp",
        MimeExtensions {
            preferred: "wbmp",
            all: &["wbmp"],
        },
    ),
    (
        "image/vnd.xiff",
        MimeExtensions {
            preferred: "xif",
            all: &["xif"],
        },
    ),
    (
        "image/vnd.zbrush.pcx",
        MimeExtensions {
            preferred: "pcx",
            all: &["pcx"],
        },
    ),
    (
        "image/webp",
        MimeExtensions {
            preferred: "webp",
            all: &["webp"],
        },
    ),
    (
        "image/wmf",
        MimeExtensions {
            preferred: "wmf",
            all: &["wmf"],
        },
    ),
    (
        "image/x-3ds",
        MimeExtensions {
            preferred: "3ds",
            all: &["3ds"],
        },
    ),
    (
        "image/x-adobe-dng",
        MimeExtensions {
            preferred: "dng",
            all: &["dng"],
        },
    ),
    (
        "image/x-cmu-raster",
        MimeExtensions {
            preferred: "ras",
            all: &["ras"],
        },
    ),
    (
        "image/x-cmx",
        MimeExtensions {
            preferred: "cmx",
            all: &["cmx"],
        },
    ),
    (
        "image/x-freehand",
        MimeExtensions {
            preferred: "fh",
            all: &["fh", "fhc", "fh4", "fh5", "fh7"],
        },
    ),
    (
        "image/x-icon",
        MimeExtensions {
            preferred: "ico",
            all: &["ico"],
        },
    ),
    (
        "image/x-jng",
        MimeExtensions {
            preferred: "jng",
            all: &["jng"],
        },
    ),
    (
        "image/x-mrsid-image",
        MimeExtensions {
            preferred: "sid",
            all: &["sid"],
        },
    ),
    (
        "image/x-ms-bmp",
        MimeExtensions {
            preferred: "bmp",
            all: &["bmp"],
        },
    ),
    (
        "image/x-pcx",
        MimeExtensions {
            preferred: "pcx",
            all: &["pcx"],
        },
    ),
    (
        "image/x-pict",
        MimeExtensions {
            preferred: "pic",
            all: &["pic", "pct"],
        },
    ),
    (
        "image/x-portable-anymap",
        MimeExtensions {
            preferred: "pnm",
            all: &["pnm"],
        },
    ),
    (
        "image/x-portable-bitmap",
        MimeExtensions {
            preferred: "pbm",
            all: &["pbm"],
        },
    ),
    (
        "image/x-portable-graymap",
        MimeExtensions {
            preferred: "pgm",
            all: &["pgm"],
        },
    ),
    (
        "image/x-portable-pixmap",
        MimeExtensions {
            preferred: "ppm",
            all: &["ppm"],
        },
    ),
    (
        "image/x-rgb",
        MimeExtensions {
            preferred: "rgb",
            all: &["rgb"],
        },
    ),
    (
        "image/x-tga",
        MimeExtensions {
            preferred: "tga",
            all: &["tga"],
        },
    ),
    (
        "image/x-xbitmap",
        MimeExtensions {
            preferred: "xbm",
            all: &["xbm"],
        },
    ),
    (
        "image/x-xpixmap",
        MimeExtensions {
            preferred: "xpm",
            all: &["xpm"],
        },
    ),
    (
        "image/x-xwindowdump",
        MimeExtensions {
            preferred: "xwd",
            all: &["xwd"],
        },
    ),
    (
        "message/disposition-notification",
        MimeExtensions {
            preferred: "disposition-notification",
            all: &["disposition-notification"],
        },
    ),
    (
        "message/global",
        MimeExtensions {
            preferred: "u8msg",
            all: &["u8msg"],
        },
    ),
    (
        "message/global-delivery-status",
        MimeExtensions {
            preferred: "u8dsn",
            all: &["u8dsn"],
        },
    ),
    (
        "message/global-disposition-notification",
        MimeExtensions {
            preferred: "u8mdn",
            all: &["u8mdn"],
        },
    ),
    (
        "message/global-headers",
        MimeExtensions {
            preferred: "u8hdr",
            all: &["u8hdr"],
        },
    ),
    (
        "message/rfc822",
        MimeExtensions {
            preferred: "eml",
            all: &["eml", "mime", "mht", "mhtml"],
        },
    ),
    (
        "message/vnd.wfa.wsc",
        MimeExtensions {
            preferred: "wsc",
            all: &["wsc"],
        },
    ),
    (
        "model/3mf",
        MimeExtensions {
            preferred: "3mf",
            all: &["3mf"],
        },
    ),
    (
        "model/gltf+json",
        MimeExtensions {
            preferred: "gltf",
            all: &["gltf"],
        },
    ),
    (
        "model/gltf-binary",
        MimeExtensions {
            preferred: "glb",
            all: &["glb"],
        },
    ),
    (
        "model/iges",
        MimeExtensions {
            preferred: "igs",
            all: &["igs", "iges"],
        },
    ),
    (
        "model/jt",
        MimeExtensions {
            preferred: "jt",
            all: &["jt"],
        },
    ),
    (
        "model/mesh",
        MimeExtensions {
            preferred: "msh",
            all: &["msh", "mesh", "silo"],
        },
    ),
    (
        "model/mtl",
        MimeExtensions {
            preferred: "mtl",
            all: &["mtl"],
        },
    ),
    (
        "model/obj",
        MimeExtensions {
            preferred: "obj",
            all: &["obj"],
        },
    ),
    (
        "model/prc",
        MimeExtensions {
            preferred: "prc",
            all: &["prc"],
        },
    ),
    (
        "model/step",
        MimeExtensions {
            preferred: "step",
            all: &["step", "stp", "stpnc", "p21", "210"],
        },
    ),
    (
        "model/step+xml",
        MimeExtensions {
            preferred: "stpx",
            all: &["stpx"],
        },
    ),
    (
        "model/step+zip",
        MimeExtensions {
            preferred: "stpz",
            all: &["stpz"],
        },
    ),
    (
        "model/step-xml+zip",
        MimeExtensions {
            preferred: "stpxz",
            all: &["stpxz"],
        },
    ),
    (
        "model/stl",
        MimeExtensions {
            preferred: "stl",
            all: &["stl"],
        },
    ),
    (
        "model/u3d",
        MimeExtensions {
            preferred: "u3d",
            all: &["u3d"],
        },
    ),
    (
        "model/vnd.bary",
        MimeExtensions {
            preferred: "bary",
            all: &["bary"],
        },
    ),
    (
        "model/vnd.cld",
        MimeExtensions {
            preferred: "cld",
            all: &["cld"],
        },
    ),
    (
        "model/vnd.collada+xml",
        MimeExtensions {
            preferred: "dae",
            all: &["dae"],
        },
    ),
    (
        "model/vnd.dwf",
        MimeExtensions {
            preferred: "dwf",
            all: &["dwf"],
        },
    ),
    (
        "model/vnd.gdl",
        MimeExtensions {
            preferred: "gdl",
            all: &["gdl"],
        },
    ),
    (
        "model/vnd.gtw",
        MimeExtensions {
            preferred: "gtw",
            all: &["gtw"],
        },
    ),
    (
        "model/vnd.mts",
        MimeExtensions {
            preferred: "mts",
            all: &["mts"],
        },
    ),
    (
        "model/vnd.opengex",
        MimeExtensions {
            preferred: "ogex",
            all: &["ogex"],
        },
    ),
    (
        "model/vnd.parasolid.transmit.binary",
        MimeExtensions {
            preferred: "x_b",
            all: &["x_b"],
        },
    ),
    (
        "model/vnd.parasolid.transmit.text",
        MimeExtensions {
            preferred: "x_t",
            all: &["x_t"],
        },
    ),
    (
        "model/vnd.pytha.pyox",
        MimeExtensions {
            preferred: "pyo",
            all: &["pyo", "pyox"],
        },
    ),
    (
        "model/vnd.sap.vds",
        MimeExtensions {
            preferred: "vds",
            all: &["vds"],
        },
    ),
    (
        "model/vnd.usda",
        MimeExtensions {
            preferred: "usda",
            all: &["usda"],
        },
    ),
    (
        "model/vnd.usdz+zip",
        MimeExtensions {
            preferred: "usdz",
            all: &["usdz"],
        },
    ),
    (
        "model/vnd.valve.source.compiled-map",
        MimeExtensions {
            preferred: "bsp",
            all: &["bsp"],
        },
    ),
    (
        "model/vnd.vtu",
        MimeExtensions {
            preferred: "vtu",
            all: &["vtu"],
        },
    ),
    (
        "model/vrml",
        MimeExtensions {
            preferred: "wrl",
            all: &["wrl", "vrml"],
        },
    ),
    (
        "model/x3d+binary",
        MimeExtensions {
            preferred: "x3db",
            all: &["x3db", "x3dbz"],
        },
    ),
    (
        "model/x3d+fastinfoset",
        MimeExtensions {
            preferred: "x3db",
            all: &["x3db"],
        },
    ),
    (
        "model/x3d+vrml",
        MimeExtensions {
            preferred: "x3dv",
            all: &["x3dv", "x3dvz"],
        },
    ),
    (
        "model/x3d+xml",
        MimeExtensions {
            preferred: "x3d",
            all: &["x3d", "x3dz"],
        },
    ),
    (
        "model/x3d-vrml",
        MimeExtensions {
            preferred: "x3dv",
            all: &["x3dv"],
        },
    ),
    (
        "text/cache-manifest",
        MimeExtensions {
            preferred: "appcache",
            all: &["appcache", "manifest"],
        },
    ),
    (
        "text/calendar",
        MimeExtensions {
            preferred: "ics",
            all: &["ics", "ifb"],
        },
    ),
    (
        "text/coffeescript",
        MimeExtensions {
            preferred: "coffee",
            all: &["coffee", "litcoffee"],
        },
    ),
    (
        "text/css",
        MimeExtensions {
            preferred: "css",
            all: &["css"],
        },
    ),
    (
        "text/csv",
        MimeExtensions {
            preferred: "csv",
            all: &["csv"],
        },
    ),
    (
        "text/html",
        MimeExtensions {
            preferred: "html",
            all: &["html", "htm", "shtml"],
        },
    ),
    (
        "text/jade",
        MimeExtensions {
            preferred: "jade",
            all: &["jade"],
        },
    ),
    (
        "text/javascript",
        MimeExtensions {
            preferred: "js",
            all: &["js", "mjs"],
        },
    ),
    (
        "text/jsx",
        MimeExtensions {
            preferred: "jsx",
            all: &["jsx"],
        },
    ),
    (
        "text/less",
        MimeExtensions {
            preferred: "less",
            all: &["less"],
        },
    ),
    (
        "text/markdown",
        MimeExtensions {
            preferred: "md",
            all: &["md", "markdown"],
        },
    ),
    (
        "text/mathml",
        MimeExtensions {
            preferred: "mml",
            all: &["mml"],
        },
    ),
    (
        "text/mdx",
        MimeExtensions {
            preferred: "mdx",
            all: &["mdx"],
        },
    ),
    (
        "text/n3",
        MimeExtensions {
            preferred: "n3",
            all: &["n3"],
        },
    ),
    (
        "text/plain",
        MimeExtensions {
            preferred: "txt",
            all: &["txt", "text", "conf", "def", "list", "log", "in", "ini"],
        },
    ),
    (
        "text/prs.lines.tag",
        MimeExtensions {
            preferred: "dsc",
            all: &["dsc"],
        },
    ),
    (
        "text/richtext",
        MimeExtensions {
            preferred: "rtx",
            all: &["rtx"],
        },
    ),
    (
        "text/rtf",
        MimeExtensions {
            preferred: "rtf",
            all: &["rtf"],
        },
    ),
    (
        "text/sgml",
        MimeExtensions {
            preferred: "sgml",
            all: &["sgml", "sgm"],
        },
    ),
    (
        "text/shex",
        MimeExtensions {
            preferred: "shex",
            all: &["shex"],
        },
    ),
    (
        "text/slim",
        MimeExtensions {
            preferred: "slim",
            all: &["slim", "slm"],
        },
    ),
    (
        "text/spdx",
        MimeExtensions {
            preferred: "spdx",
            all: &["spdx"],
        },
    ),
    (
        "text/stylus",
        MimeExtensions {
            preferred: "stylus",
            all: &["stylus", "styl"],
        },
    ),
    (
        "text/tab-separated-values",
        MimeExtensions {
            preferred: "tsv",
            all: &["tsv"],
        },
    ),
    (
        "text/troff",
        MimeExtensions {
            preferred: "t",
            all: &["t", "tr", "roff", "man", "me", "ms"],
        },
    ),
    (
        "text/turtle",
        MimeExtensions {
            preferred: "ttl",
            all: &["ttl"],
        },
    ),
    (
        "text/uri-list",
        MimeExtensions {
            preferred: "uri",
            all: &["uri", "uris", "urls"],
        },
    ),
    (
        "text/vcard",
        MimeExtensions {
            preferred: "vcard",
            all: &["vcard"],
        },
    ),
    (
        "text/vnd.curl",
        MimeExtensions {
            preferred: "curl",
            all: &["curl"],
        },
    ),
    (
        "text/vnd.curl.dcurl",
        MimeExtensions {
            preferred: "dcurl",
            all: &["dcurl"],
        },
    ),
    (
        "text/vnd.curl.mcurl",
        MimeExtensions {
            preferred: "mcurl",
            all: &["mcurl"],
        },
    ),
    (
        "text/vnd.curl.scurl",
        MimeExtensions {
            preferred: "scurl",
            all: &["scurl"],
        },
    ),
    (
        "text/vnd.dvb.subtitle",
        MimeExtensions {
            preferred: "sub",
            all: &["sub"],
        },
    ),
    (
        "text/vnd.familysearch.gedcom",
        MimeExtensions {
            preferred: "ged",
            all: &["ged"],
        },
    ),
    (
        "text/vnd.fly",
        MimeExtensions {
            preferred: "fly",
            all: &["fly"],
        },
    ),
    (
        "text/vnd.fmi.flexstor",
        MimeExtensions {
            preferred: "flx",
            all: &["flx"],
        },
    ),
    (
        "text/vnd.graphviz",
        MimeExtensions {
            preferred: "gv",
            all: &["gv"],
        },
    ),
    (
        "text/vnd.in3d.3dml",
        MimeExtensions {
            preferred: "3dml",
            all: &["3dml"],
        },
    ),
    (
        "text/vnd.in3d.spot",
        MimeExtensions {
            preferred: "spot",
            all: &["spot"],
        },
    ),
    (
        "text/vnd.sun.j2me.app-descriptor",
        MimeExtensions {
            preferred: "jad",
            all: &["jad"],
        },
    ),
    (
        "text/vnd.wap.wml",
        MimeExtensions {
            preferred: "wml",
            all: &["wml"],
        },
    ),
    (
        "text/vnd.wap.wmlscript",
        MimeExtensions {
            preferred: "wmls",
            all: &["wmls"],
        },
    ),
    (
        "text/vtt",
        MimeExtensions {
            preferred: "vtt",
            all: &["vtt"],
        },
    ),
    (
        "text/wgsl",
        MimeExtensions {
            preferred: "wgsl",
            all: &["wgsl"],
        },
    ),
    (
        "text/x-asm",
        MimeExtensions {
            preferred: "s",
            all: &["s", "asm"],
        },
    ),
    (
        "text/x-c",
        MimeExtensions {
            preferred: "c",
            all: &["c", "cc", "cxx", "cpp", "h", "hh", "dic"],
        },
    ),
    (
        "text/x-component",
        MimeExtensions {
            preferred: "htc",
            all: &["htc"],
        },
    ),
    (
        "text/x-fortran",
        MimeExtensions {
            preferred: "f",
            all: &["f", "for", "f77", "f90"],
        },
    ),
    (
        "text/x-handlebars-template",
        MimeExtensions {
            preferred: "hbs",
            all: &["hbs"],
        },
    ),
    (
        "text/x-java-source",
        MimeExtensions {
            preferred: "java",
            all: &["java"],
        },
    ),
    (
        "text/x-lua",
        MimeExtensions {
            preferred: "lua",
            all: &["lua"],
        },
    ),
    (
        "text/x-markdown",
        MimeExtensions {
            preferred: "mkd",
            all: &["mkd"],
        },
    ),
    (
        "text/x-nfo",
        MimeExtensions {
            preferred: "nfo",
            all: &["nfo"],
        },
    ),
    (
        "text/x-opml",
        MimeExtensions {
            preferred: "opml",
            all: &["opml"],
        },
    ),
    (
        "text/x-org",
        MimeExtensions {
            preferred: "org",
            all: &["org"],
        },
    ),
    (
        "text/x-pascal",
        MimeExtensions {
            preferred: "p",
            all: &["p", "pas"],
        },
    ),
    (
        "text/x-processing",
        MimeExtensions {
            preferred: "pde",
            all: &["pde"],
        },
    ),
    (
        "text/x-sass",
        MimeExtensions {
            preferred: "sass",
            all: &["sass"],
        },
    ),
    (
        "text/x-scss",
        MimeExtensions {
            preferred: "scss",
            all: &["scss"],
        },
    ),
    (
        "text/x-setext",
        MimeExtensions {
            preferred: "etx",
            all: &["etx"],
        },
    ),
    (
        "text/x-sfv",
        MimeExtensions {
            preferred: "sfv",
            all: &["sfv"],
        },
    ),
    (
        "text/x-suse-ymp",
        MimeExtensions {
            preferred: "ymp",
            all: &["ymp"],
        },
    ),
    (
        "text/x-uuencode",
        MimeExtensions {
            preferred: "uu",
            all: &["uu"],
        },
    ),
    (
        "text/x-vcalendar",
        MimeExtensions {
            preferred: "vcs",
            all: &["vcs"],
        },
    ),
    (
        "text/x-vcard",
        MimeExtensions {
            preferred: "vcf",
            all: &["vcf"],
        },
    ),
    (
        "text/xml",
        MimeExtensions {
            preferred: "xml",
            all: &["xml"],
        },
    ),
    (
        "text/yaml",
        MimeExtensions {
            preferred: "yaml",
            all: &["yaml", "yml"],
        },
    ),
    (
        "video/3gpp",
        MimeExtensions {
            preferred: "3gp",
            all: &["3gp", "3gpp"],
        },
    ),
    (
        "video/3gpp2",
        MimeExtensions {
            preferred: "3g2",
            all: &["3g2"],
        },
    ),
    (
        "video/h261",
        MimeExtensions {
            preferred: "h261",
            all: &["h261"],
        },
    ),
    (
        "video/h263",
        MimeExtensions {
            preferred: "h263",
            all: &["h263"],
        },
    ),
    (
        "video/h264",
        MimeExtensions {
            preferred: "h264",
            all: &["h264"],
        },
    ),
    (
        "video/iso.segment",
        MimeExtensions {
            preferred: "m4s",
            all: &["m4s"],
        },
    ),
    (
        "video/jpeg",
        MimeExtensions {
            preferred: "jpgv",
            all: &["jpgv"],
        },
    ),
    (
        "video/jpm",
        MimeExtensions {
            preferred: "jpm",
            all: &["jpm", "jpgm"],
        },
    ),
    (
        "video/mj2",
        MimeExtensions {
            preferred: "mj2",
            all: &["mj2", "mjp2"],
        },
    ),
    (
        "video/mp2t",
        MimeExtensions {
            preferred: "ts",
            all: &["ts", "m2t", "m2ts", "mts"],
        },
    ),
    (
        "video/mp4",
        MimeExtensions {
            preferred: "mp4",
            all: &["mp4", "mp4v", "mpg4"],
        },
    ),
    (
        "video/mpeg",
        MimeExtensions {
            preferred: "mpeg",
            all: &["mpeg", "mpg", "mpe", "m1v", "m2v"],
        },
    ),
    (
        "video/ogg",
        MimeExtensions {
            preferred: "ogv",
            all: &["ogv"],
        },
    ),
    (
        "video/quicktime",
        MimeExtensions {
            preferred: "qt",
            all: &["qt", "mov"],
        },
    ),
    (
        "video/vnd.dece.hd",
        MimeExtensions {
            preferred: "uvh",
            all: &["uvh", "uvvh"],
        },
    ),
    (
        "video/vnd.dece.mobile",
        MimeExtensions {
            preferred: "uvm",
            all: &["uvm", "uvvm"],
        },
    ),
    (
        "video/vnd.dece.pd",
        MimeExtensions {
            preferred: "uvp",
            all: &["uvp", "uvvp"],
        },
    ),
    (
        "video/vnd.dece.sd",
        MimeExtensions {
            preferred: "uvs",
            all: &["uvs", "uvvs"],
        },
    ),
    (
        "video/vnd.dece.video",
        MimeExtensions {
            preferred: "uvv",
            all: &["uvv", "uvvv"],
        },
    ),
    (
        "video/vnd.dvb.file",
        MimeExtensions {
            preferred: "dvb",
            all: &["dvb"],
        },
    ),
    (
        "video/vnd.fvt",
        MimeExtensions {
            preferred: "fvt",
            all: &["fvt"],
        },
    ),
    (
        "video/vnd.mpegurl",
        MimeExtensions {
            preferred: "mxu",
            all: &["mxu", "m4u"],
        },
    ),
    (
        "video/vnd.ms-playready.media.pyv",
        MimeExtensions {
            preferred: "pyv",
            all: &["pyv"],
        },
    ),
    (
        "video/vnd.uvvu.mp4",
        MimeExtensions {
            preferred: "uvu",
            all: &["uvu", "uvvu"],
        },
    ),
    (
        "video/vnd.vivo",
        MimeExtensions {
            preferred: "viv",
            all: &["viv"],
        },
    ),
    (
        "video/webm",
        MimeExtensions {
            preferred: "webm",
            all: &["webm"],
        },
    ),
    (
        "video/x-f4v",
        MimeExtensions {
            preferred: "f4v",
            all: &["f4v"],
        },
    ),
    (
        "video/x-fli",
        MimeExtensions {
            preferred: "fli",
            all: &["fli"],
        },
    ),
    (
        "video/x-flv",
        MimeExtensions {
            preferred: "flv",
            all: &["flv"],
        },
    ),
    (
        "video/x-m4v",
        MimeExtensions {
            preferred: "m4v",
            all: &["m4v"],
        },
    ),
    (
        "video/x-matroska",
        MimeExtensions {
            preferred: "mkv",
            all: &["mkv", "mk3d", "mks"],
        },
    ),
    (
        "video/x-mng",
        MimeExtensions {
            preferred: "mng",
            all: &["mng"],
        },
    ),
    (
        "video/x-ms-asf",
        MimeExtensions {
            preferred: "asf",
            all: &["asf", "asx"],
        },
    ),
    (
        "video/x-ms-vob",
        MimeExtensions {
            preferred: "vob",
            all: &["vob"],
        },
    ),
    (
        "video/x-ms-wm",
        MimeExtensions {
            preferred: "wm",
            all: &["wm"],
        },
    ),
    (
        "video/x-ms-wmv",
        MimeExtensions {
            preferred: "wmv",
            all: &["wmv"],
        },
    ),
    (
        "video/x-ms-wmx",
        MimeExtensions {
            preferred: "wmx",
            all: &["wmx"],
        },
    ),
    (
        "video/x-ms-wvx",
        MimeExtensions {
            preferred: "wvx",
            all: &["wvx"],
        },
    ),
    (
        "video/x-msvideo",
        MimeExtensions {
            preferred: "avi",
            all: &["avi"],
        },
    ),
    (
        "video/x-sgi-movie",
        MimeExtensions {
            preferred: "movie",
            all: &["movie"],
        },
    ),
    (
        "video/x-smv",
        MimeExtensions {
            preferred: "smv",
            all: &["smv"],
        },
    ),
    (
        "x-conference/x-cooltalk",
        MimeExtensions {
            preferred: "ice",
            all: &["ice"],
        },
    ),
];
