//! ODBC 3.8 capability discovery (`SQLGetInfoW`, `SQLGetFunctions`, `SQLGetTypeInfoW`)
//! tailored for Power BI Desktop (Mashup Engine) and .NET System.Data.Odbc.

use crate::odbc_types::*;
use crate::result::{ColumnMeta, ResultSet};

// SQLGetInfo InfoType constants
pub const SQL_MAX_DRIVER_CONNECTIONS: SQLUSMALLINT = 0;
pub const SQL_MAX_CONCURRENT_ACTIVITIES: SQLUSMALLINT = 1;
pub const SQL_DATA_SOURCE_NAME: SQLUSMALLINT = 2;
pub const SQL_DRIVER_NAME: SQLUSMALLINT = 6;
pub const SQL_DRIVER_VER: SQLUSMALLINT = 7;
pub const SQL_FETCH_DIRECTION: SQLUSMALLINT = 8;
pub const SQL_ODBC_API_CONFORMANCE: SQLUSMALLINT = 9;
pub const SQL_ODBC_SQL_CONFORMANCE: SQLUSMALLINT = 15;
pub const SQL_DBMS_NAME: SQLUSMALLINT = 17;
pub const SQL_DBMS_VER: SQLUSMALLINT = 18;
pub const SQL_SCROLL_CONCURRENCY: SQLUSMALLINT = 43;
pub const SQL_SCROLL_OPTIONS: SQLUSMALLINT = 44;
pub const SQL_TXN_CAPABLE: SQLUSMALLINT = 46;
pub const SQL_USER_NAME: SQLUSMALLINT = 47;
pub const SQL_SEARCH_PATTERN_ESCAPE: SQLUSMALLINT = 14;
pub const SQL_IDENTIFIER_CASE: SQLUSMALLINT = 28;
pub const SQL_IDENTIFIER_QUOTE_CHAR: SQLUSMALLINT = 29;
pub const SQL_MAX_COLUMN_NAME_LEN: SQLUSMALLINT = 30;
pub const SQL_MAX_CURSOR_NAME_LEN: SQLUSMALLINT = 31;
pub const SQL_MAX_SCHEMA_NAME_LEN: SQLUSMALLINT = 32;
pub const SQL_MAX_CATALOG_NAME_LEN: SQLUSMALLINT = 34;
pub const SQL_MAX_TABLE_NAME_LEN: SQLUSMALLINT = 35;
pub const SQL_CURSOR_COMMIT_BEHAVIOR: SQLUSMALLINT = 23;
pub const SQL_CURSOR_ROLLBACK_BEHAVIOR: SQLUSMALLINT = 24;
pub const SQL_DATA_SOURCE_READ_ONLY: SQLUSMALLINT = 25;
pub const SQL_DEFAULT_TXN_ISOLATION: SQLUSMALLINT = 26;
pub const SQL_CONCAT_NULL_BEHAVIOR: SQLUSMALLINT = 22;
pub const SQL_EXPRESSIONS_IN_ORDERBY: SQLUSMALLINT = 27;
pub const SQL_CORRELATION_NAME: SQLUSMALLINT = 74;
pub const SQL_NON_NULLABLE_COLUMNS: SQLUSMALLINT = 75;
pub const SQL_DRIVER_ODBC_VER: SQLUSMALLINT = 77;
pub const SQL_GETDATA_EXTENSIONS: SQLUSMALLINT = 81;
pub const SQL_COLUMN_ALIAS: SQLUSMALLINT = 87;
pub const SQL_GROUP_BY: SQLUSMALLINT = 88;
pub const SQL_KEYWORDS: SQLUSMALLINT = 89;
pub const SQL_ORDER_BY_COLUMNS_IN_SELECT: SQLUSMALLINT = 90;
pub const SQL_SCHEMA_USAGE: SQLUSMALLINT = 91;
pub const SQL_CATALOG_USAGE: SQLUSMALLINT = 92;
pub const SQL_QUOTED_IDENTIFIER_CASE: SQLUSMALLINT = 93;
pub const SQL_SPECIAL_CHARACTERS: SQLUSMALLINT = 94;
pub const SQL_MAX_COLUMNS_IN_GROUP_BY: SQLUSMALLINT = 97;
pub const SQL_MAX_COLUMNS_IN_ORDER_BY: SQLUSMALLINT = 99;
pub const SQL_MAX_COLUMNS_IN_SELECT: SQLUSMALLINT = 100;
pub const SQL_MAX_COLUMNS_IN_TABLE: SQLUSMALLINT = 101;
pub const SQL_MAX_TABLES_IN_SELECT: SQLUSMALLINT = 106;
pub const SQL_CATALOG_LOCATION: SQLUSMALLINT = 114;
pub const SQL_CATALOG_NAME_SEPARATOR: SQLUSMALLINT = 41;
pub const SQL_CATALOG_TERM: SQLUSMALLINT = 42;
pub const SQL_SCHEMA_TERM: SQLUSMALLINT = 39;
pub const SQL_TABLE_TERM: SQLUSMALLINT = 45;
pub const SQL_CATALOG_NAME: SQLUSMALLINT = 10003;
pub const SQL_COLLATION_SEQ: SQLUSMALLINT = 10004;
pub const SQL_SQL_CONFORMANCE: SQLUSMALLINT = 118;
pub const SQL_OJ_CAPABILITIES: SQLUSMALLINT = 115;
pub const SQL_NUMERIC_FUNCTIONS: SQLUSMALLINT = 49;
pub const SQL_STRING_FUNCTIONS: SQLUSMALLINT = 50;
pub const SQL_SYSTEM_FUNCTIONS: SQLUSMALLINT = 51;
pub const SQL_TIMEDATE_FUNCTIONS: SQLUSMALLINT = 52;
pub const SQL_CONVERT_FUNCTIONS: SQLUSMALLINT = 48;
pub const SQL_SQL92_PREDICATES: SQLUSMALLINT = 160;
pub const SQL_SQL92_RELATIONAL_JOIN_OPERATORS: SQLUSMALLINT = 161;
pub const SQL_SQL92_VALUE_EXPRESSIONS: SQLUSMALLINT = 165;
pub const SQL_AGGREGATE_FUNCTIONS: SQLUSMALLINT = 169;
pub const SQL_NULL_COLLATION: SQLUSMALLINT = 85;
pub const SQL_SERVER_NAME: SQLUSMALLINT = 13;
pub const SQL_DATABASE_NAME: SQLUSMALLINT = 16;
pub const SQL_MAX_IDENTIFIER_LEN: SQLUSMALLINT = 10005;
pub const SQL_ASYNC_MODE: SQLUSMALLINT = 10021;
pub const SQL_ODBC_INTERFACE_CONFORMANCE: SQLUSMALLINT = 152;
pub const SQL_FORWARD_ONLY_CURSOR_ATTRIBUTES1: SQLUSMALLINT = 146;
pub const SQL_FORWARD_ONLY_CURSOR_ATTRIBUTES2: SQLUSMALLINT = 147;
pub const SQL_PARAM_ARRAY_ROW_COUNTS: SQLUSMALLINT = 153;
pub const SQL_PARAM_ARRAY_SELECTS: SQLUSMALLINT = 154;

pub const SQL_API_ALL_FUNCTIONS: SQLUSMALLINT = 0;
pub const SQL_API_ODBC3_ALL_FUNCTIONS: SQLUSMALLINT = 999;

pub enum InfoValue {
    Str(String),
    U16(u16),
    U32(u32),
}

pub fn lookup_info(
    info_type: SQLUSMALLINT,
    dsn: &str,
    catalog: &str,
    schema: &str,
    region: &str,
) -> InfoValue {
    match info_type {
        SQL_DATA_SOURCE_NAME => InfoValue::Str(dsn.to_string()),
        SQL_DRIVER_NAME => InfoValue::Str("athena_odbc.dll".to_string()),
        SQL_DRIVER_VER => InfoValue::Str("00.01.0000".to_string()),
        SQL_DRIVER_ODBC_VER => InfoValue::Str("03.80".to_string()),
        SQL_DBMS_NAME => InfoValue::Str("Amazon Athena".to_string()),
        SQL_DBMS_VER => InfoValue::Str("03.00.0000".to_string()),
        SQL_SERVER_NAME => InfoValue::Str(format!("athena.{}.amazonaws.com", region)),
        SQL_DATABASE_NAME => InfoValue::Str(catalog.to_string()),
        SQL_USER_NAME => InfoValue::Str(schema.to_string()),
        SQL_IDENTIFIER_QUOTE_CHAR => InfoValue::Str("\"".to_string()),
        SQL_CATALOG_NAME_SEPARATOR => InfoValue::Str(".".to_string()),
        SQL_CATALOG_TERM => InfoValue::Str("catalog".to_string()),
        SQL_SCHEMA_TERM => InfoValue::Str("database".to_string()),
        SQL_TABLE_TERM => InfoValue::Str("table".to_string()),
        SQL_SEARCH_PATTERN_ESCAPE => InfoValue::Str("\\".to_string()),
        SQL_DATA_SOURCE_READ_ONLY => InfoValue::Str("N".to_string()),
        SQL_EXPRESSIONS_IN_ORDERBY => InfoValue::Str("Y".to_string()),
        SQL_COLUMN_ALIAS => InfoValue::Str("Y".to_string()),
        SQL_ORDER_BY_COLUMNS_IN_SELECT => InfoValue::Str("N".to_string()),
        SQL_CATALOG_NAME => InfoValue::Str("Y".to_string()),
        SQL_COLLATION_SEQ => InfoValue::Str("UTF-8".to_string()),
        SQL_SPECIAL_CHARACTERS => InfoValue::Str("_".to_string()),
        SQL_KEYWORDS => InfoValue::Str("".to_string()),

        // U16 capabilities
        SQL_MAX_DRIVER_CONNECTIONS => InfoValue::U16(0),
        SQL_MAX_CONCURRENT_ACTIVITIES => InfoValue::U16(0),
        SQL_ODBC_API_CONFORMANCE => InfoValue::U16(2), // SQL_OAC_LEVEL2
        SQL_ODBC_SQL_CONFORMANCE => InfoValue::U16(1), // SQL_OSC_CORE
        SQL_TXN_CAPABLE => InfoValue::U16(0),          // SQL_TC_NONE
        SQL_CURSOR_COMMIT_BEHAVIOR => InfoValue::U16(2), // SQL_CB_PRESERVE
        SQL_CURSOR_ROLLBACK_BEHAVIOR => InfoValue::U16(2),
        SQL_CONCAT_NULL_BEHAVIOR => InfoValue::U16(0), // SQL_CB_NULL
        SQL_IDENTIFIER_CASE => InfoValue::U16(4),      // SQL_IC_MIXED
        SQL_QUOTED_IDENTIFIER_CASE => InfoValue::U16(3), // SQL_IC_SENSITIVE
        SQL_CORRELATION_NAME => InfoValue::U16(2),     // SQL_CN_ANY
        SQL_NON_NULLABLE_COLUMNS => InfoValue::U16(1), // SQL_NNC_NON_NULL
        SQL_GROUP_BY => InfoValue::U16(2),             // SQL_GB_GROUP_BY_CONTAINS_SELECT
        SQL_CATALOG_LOCATION => InfoValue::U16(1),     // SQL_CL_START
        SQL_NULL_COLLATION => InfoValue::U16(4),       // SQL_NC_LOW
        SQL_MAX_COLUMN_NAME_LEN => InfoValue::U16(255),
        SQL_MAX_CURSOR_NAME_LEN => InfoValue::U16(128),
        SQL_MAX_SCHEMA_NAME_LEN => InfoValue::U16(255),
        SQL_MAX_CATALOG_NAME_LEN => InfoValue::U16(255),
        SQL_MAX_TABLE_NAME_LEN => InfoValue::U16(255),
        SQL_MAX_IDENTIFIER_LEN => InfoValue::U16(255),
        SQL_MAX_COLUMNS_IN_GROUP_BY => InfoValue::U16(0),
        SQL_MAX_COLUMNS_IN_ORDER_BY => InfoValue::U16(0),
        SQL_MAX_COLUMNS_IN_SELECT => InfoValue::U16(0),
        SQL_MAX_COLUMNS_IN_TABLE => InfoValue::U16(0),
        SQL_MAX_TABLES_IN_SELECT => InfoValue::U16(0),

        // U32 bitmasks
        SQL_FETCH_DIRECTION => InfoValue::U32(1), // SQL_FD_FETCH_NEXT
        SQL_SCROLL_CONCURRENCY => InfoValue::U32(1), // SQL_SCCO_READ_ONLY
        SQL_SCROLL_OPTIONS => InfoValue::U32(1),  // SQL_SO_FORWARD_ONLY
        SQL_DEFAULT_TXN_ISOLATION => InfoValue::U32(0),
        SQL_GETDATA_EXTENSIONS => InfoValue::U32(1 | 2), // SQL_GD_ANY_COLUMN | SQL_GD_ANY_ORDER
        SQL_SCHEMA_USAGE => InfoValue::U32(1 | 4),       // SQL_SU_DML_STATEMENTS | SQL_SU_TABLE_DEFINITIONS
        SQL_CATALOG_USAGE => InfoValue::U32(1 | 4),      // SQL_CU_DML_STATEMENTS | SQL_CU_TABLE_DEFINITIONS
        SQL_SQL_CONFORMANCE => InfoValue::U32(1),        // SQL_SC_SQL92_ENTRY
        SQL_ODBC_INTERFACE_CONFORMANCE => InfoValue::U32(1), // SQL_OIC_CORE
        SQL_OJ_CAPABILITIES => InfoValue::U32(0x7F),     // LEFT/RIGHT/FULL/NESTED/NOT_ORDERED/INNER/ALL_COMP
        SQL_AGGREGATE_FUNCTIONS => InfoValue::U32(0x7F), // ALL/AVG/COUNT/DISTINCT/MAX/MIN/SUM
        SQL_SQL92_PREDICATES => InfoValue::U32(0x1FFF),
        SQL_SQL92_RELATIONAL_JOIN_OPERATORS => InfoValue::U32(0x3FF),
        SQL_SQL92_VALUE_EXPRESSIONS => InfoValue::U32(0x0F),
        SQL_NUMERIC_FUNCTIONS => InfoValue::U32(0x00FF_FFFF),
        SQL_STRING_FUNCTIONS => InfoValue::U32(0x00FF_FFFF),
        SQL_TIMEDATE_FUNCTIONS => InfoValue::U32(0x00FF_FFFF),
        SQL_SYSTEM_FUNCTIONS => InfoValue::U32(0x07),
        SQL_CONVERT_FUNCTIONS => InfoValue::U32(0x02), // SQL_FN_CVT_CAST
        SQL_ASYNC_MODE => InfoValue::U32(0),           // SQL_AM_NONE
        SQL_FORWARD_ONLY_CURSOR_ATTRIBUTES1 => InfoValue::U32(1), // SQL_CA1_NEXT
        SQL_FORWARD_ONLY_CURSOR_ATTRIBUTES2 => InfoValue::U32(1), // SQL_CA2_READ_ONLY_CONCURRENCY
        SQL_PARAM_ARRAY_ROW_COUNTS => InfoValue::U32(2),          // SQL_PARC_NO_BATCH
        SQL_PARAM_ARRAY_SELECTS => InfoValue::U32(3),             // SQL_PAS_NO_SELECT
        _ => InfoValue::U32(0),
    }
}

/// Supported ODBC 3.8 function IDs for `SQLGetFunctions` (exact 1:1 match with `exports.def` & Microsoft `sql.h`/`sqlext.h`).
pub const SUPPORTED_FUNCTIONS: &[SQLUSMALLINT] = &[
    3,    // SQL_API_SQLALLOCSTMT
    4,    // SQL_API_SQLBINDCOL
    5,    // SQL_API_SQLCANCEL
    6,    // SQL_API_SQLCOLATTRIBUTE / SQL_API_SQLCOLATTRIBUTES
    7,    // SQL_API_SQLCONNECT
    8,    // SQL_API_SQLDESCRIBECOL
    9,    // SQL_API_SQLDISCONNECT
    11,   // SQL_API_SQLEXECDIRECT
    12,   // SQL_API_SQLEXECUTE
    13,   // SQL_API_SQLFETCH
    16,   // SQL_API_SQLFREESTMT
    17,   // SQL_API_SQLGETCURSORNAME
    18,   // SQL_API_SQLNUMRESULTCOLS
    19,   // SQL_API_SQLPREPARE
    20,   // SQL_API_SQLROWCOUNT
    21,   // SQL_API_SQLSETCURSORNAME
    40,   // SQL_API_SQLCOLUMNS
    41,   // SQL_API_SQLDRIVERCONNECT
    43,   // SQL_API_SQLGETDATA
    44,   // SQL_API_SQLGETFUNCTIONS
    45,   // SQL_API_SQLGETINFO
    47,   // SQL_API_SQLGETTYPEINFO
    52,   // SQL_API_SQLSPECIALCOLUMNS
    53,   // SQL_API_SQLSTATISTICS
    54,   // SQL_API_SQLTABLES
    55,   // SQL_API_SQLBROWSECONNECT
    59,   // SQL_API_SQLEXTENDEDFETCH
    60,   // SQL_API_SQLFOREIGNKEYS
    61,   // SQL_API_SQLMORERESULTS
    62,   // SQL_API_SQLNATIVESQL
    63,   // SQL_API_SQLNUMPARAMS
    65,   // SQL_API_SQLPRIMARYKEYS
    72,   // SQL_API_SQLBINDPARAMETER
    1001, // SQL_API_SQLALLOCHANDLE
    1003, // SQL_API_SQLCLOSECURSOR
    1005, // SQL_API_SQLENDTRAN
    1006, // SQL_API_SQLFREEHANDLE
    1007, // SQL_API_SQLGETCONNECTATTR
    1008, // SQL_API_SQLGETDESCFIELD
    1009, // SQL_API_SQLGETDESCREC
    1010, // SQL_API_SQLGETDIAGFIELD
    1011, // SQL_API_SQLGETDIAGREC
    1012, // SQL_API_SQLGETENVATTR
    1014, // SQL_API_SQLGETSTMTATTR
    1016, // SQL_API_SQLSETCONNECTATTR
    1017, // SQL_API_SQLSETDESCFIELD
    1018, // SQL_API_SQLSETDESCREC
    1019, // SQL_API_SQLSETENVATTR
    1020, // SQL_API_SQLSETSTMTATTR
    1021, // SQL_API_SQLFETCHSCROLL
];

pub fn build_type_info_result_set(requested_type: SQLSMALLINT) -> ResultSet {
    let cols = vec![
        ColumnMeta::static_varchar("TYPE_NAME", 128),
        ColumnMeta::static_smallint("DATA_TYPE"),
        ColumnMeta::static_int("COLUMN_SIZE"),
        ColumnMeta::static_varchar("LITERAL_PREFIX", 16),
        ColumnMeta::static_varchar("LITERAL_SUFFIX", 16),
        ColumnMeta::static_varchar("CREATE_PARAMS", 64),
        ColumnMeta::static_smallint("NULLABLE"),
        ColumnMeta::static_smallint("CASE_SENSITIVE"),
        ColumnMeta::static_smallint("SEARCHABLE"),
        ColumnMeta::static_smallint("UNSIGNED_ATTRIBUTE"),
        ColumnMeta::static_smallint("FIXED_PREC_SCALE"),
        ColumnMeta::static_smallint("AUTO_UNIQUE_VALUE"),
        ColumnMeta::static_varchar("LOCAL_TYPE_NAME", 128),
        ColumnMeta::static_smallint("MINIMUM_SCALE"),
        ColumnMeta::static_smallint("MAXIMUM_SCALE"),
        ColumnMeta::static_smallint("SQL_DATA_TYPE"),
        ColumnMeta::static_smallint("SQL_DATETIME_SUB"),
        ColumnMeta::static_int("NUM_PREC_RADIX"),
        ColumnMeta::static_smallint("INTERVAL_PRECISION"),
    ];

    struct TypeRow {
        name: &'static str,
        data_type: SQLSMALLINT,
        col_size: i32,
        prefix: Option<&'static str>,
        suffix: Option<&'static str>,
        params: Option<&'static str>,
        case_sens: i16,
        searchable: i16,
        unsigned: Option<i16>,
        min_scale: Option<i16>,
        max_scale: Option<i16>,
        sql_type: SQLSMALLINT,
        dt_sub: Option<i16>,
        radix: Option<i32>,
    }

    let catalog: &[TypeRow] = &[
        TypeRow {
            name: "varchar",
            data_type: SQL_WVARCHAR,
            col_size: 16384,
            prefix: Some("'"),
            suffix: Some("'"),
            params: Some("length"),
            case_sens: 1,
            searchable: 3,
            unsigned: None,
            min_scale: None,
            max_scale: None,
            sql_type: SQL_WVARCHAR,
            dt_sub: None,
            radix: None,
        },
        TypeRow {
            name: "varchar",
            data_type: SQL_VARCHAR,
            col_size: 16384,
            prefix: Some("'"),
            suffix: Some("'"),
            params: Some("length"),
            case_sens: 1,
            searchable: 3,
            unsigned: None,
            min_scale: None,
            max_scale: None,
            sql_type: SQL_VARCHAR,
            dt_sub: None,
            radix: None,
        },
        TypeRow {
            name: "bigint",
            data_type: SQL_BIGINT,
            col_size: 19,
            prefix: None,
            suffix: None,
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: Some(0),
            min_scale: Some(0),
            max_scale: Some(0),
            sql_type: SQL_BIGINT,
            dt_sub: None,
            radix: Some(10),
        },
        TypeRow {
            name: "integer",
            data_type: SQL_INTEGER_TYPE,
            col_size: 10,
            prefix: None,
            suffix: None,
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: Some(0),
            min_scale: Some(0),
            max_scale: Some(0),
            sql_type: SQL_INTEGER_TYPE,
            dt_sub: None,
            radix: Some(10),
        },
        TypeRow {
            name: "smallint",
            data_type: SQL_SMALLINT_TYPE,
            col_size: 5,
            prefix: None,
            suffix: None,
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: Some(0),
            min_scale: Some(0),
            max_scale: Some(0),
            sql_type: SQL_SMALLINT_TYPE,
            dt_sub: None,
            radix: Some(10),
        },
        TypeRow {
            name: "tinyint",
            data_type: SQL_TINYINT,
            col_size: 3,
            prefix: None,
            suffix: None,
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: Some(0),
            min_scale: Some(0),
            max_scale: Some(0),
            sql_type: SQL_TINYINT,
            dt_sub: None,
            radix: Some(10),
        },
        TypeRow {
            name: "double",
            data_type: SQL_DOUBLE,
            col_size: 15,
            prefix: None,
            suffix: None,
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: Some(0),
            min_scale: None,
            max_scale: None,
            sql_type: SQL_DOUBLE,
            dt_sub: None,
            radix: Some(2),
        },
        TypeRow {
            name: "real",
            data_type: SQL_REAL,
            col_size: 7,
            prefix: None,
            suffix: None,
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: Some(0),
            min_scale: None,
            max_scale: None,
            sql_type: SQL_REAL,
            dt_sub: None,
            radix: Some(2),
        },
        TypeRow {
            name: "decimal",
            data_type: SQL_DECIMAL,
            col_size: 38,
            prefix: None,
            suffix: None,
            params: Some("precision,scale"),
            case_sens: 0,
            searchable: 2,
            unsigned: Some(0),
            min_scale: Some(0),
            max_scale: Some(38),
            sql_type: SQL_DECIMAL,
            dt_sub: None,
            radix: Some(10),
        },
        TypeRow {
            name: "boolean",
            data_type: SQL_BIT,
            col_size: 1,
            prefix: None,
            suffix: None,
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: Some(1),
            min_scale: None,
            max_scale: None,
            sql_type: SQL_BIT,
            dt_sub: None,
            radix: None,
        },
        TypeRow {
            name: "date",
            data_type: SQL_TYPE_DATE,
            col_size: 10,
            prefix: Some("DATE '"),
            suffix: Some("'"),
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: None,
            min_scale: None,
            max_scale: None,
            sql_type: SQL_DATETIME,
            dt_sub: Some(1),
            radix: None,
        },
        TypeRow {
            name: "timestamp",
            data_type: SQL_TYPE_TIMESTAMP,
            col_size: 29,
            prefix: Some("TIMESTAMP '"),
            suffix: Some("'"),
            params: None,
            case_sens: 0,
            searchable: 2,
            unsigned: None,
            min_scale: Some(0),
            max_scale: Some(9),
            sql_type: SQL_DATETIME,
            dt_sub: Some(3),
            radix: None,
        },
        TypeRow {
            name: "varbinary",
            data_type: SQL_VARBINARY,
            col_size: 65535,
            prefix: Some("X'"),
            suffix: Some("'"),
            params: None,
            case_sens: 0,
            searchable: 0,
            unsigned: None,
            min_scale: None,
            max_scale: None,
            sql_type: SQL_VARBINARY,
            dt_sub: None,
            radix: None,
        },
    ];

    let mut rows = Vec::new();
    for t in catalog {
        if requested_type != 0 && requested_type != t.data_type {
            continue;
        }
        rows.push(vec![
            Some(t.name.to_string()),
            Some(t.data_type.to_string()),
            Some(t.col_size.to_string()),
            t.prefix.map(str::to_string),
            t.suffix.map(str::to_string),
            t.params.map(str::to_string),
            Some("1".to_string()),
            Some(t.case_sens.to_string()),
            Some(t.searchable.to_string()),
            t.unsigned.map(|v| v.to_string()),
            Some("0".to_string()),
            Some("0".to_string()),
            Some(t.name.to_string()),
            t.min_scale.map(|v| v.to_string()),
            t.max_scale.map(|v| v.to_string()),
            Some(t.sql_type.to_string()),
            t.dt_sub.map(|v| v.to_string()),
            t.radix.map(|v| v.to_string()),
            None,
        ]);
    }

    ResultSet::from_static(cols, rows)
}
