{-# LANGUAGE LambdaCase #-}

module XynScore.Parser
  ( parseProgram
  , parseExprText
  , formatParseError
  ) where

import Control.Monad (void)
import Data.Char (chr, digitToInt, isAsciiLower, isAsciiUpper, isDigit)
import Data.Functor (($>))
import qualified Data.List.NonEmpty as NE
import Data.Maybe (fromMaybe)
import Data.Text (Text)
import qualified Data.Text as T
import Data.Void (Void)
import Text.Megaparsec
import Text.Megaparsec.Char
import qualified Text.Megaparsec.Char.Lexer as L
import XynScore.AST

type Parser = Parsec Void Text

-- | Parse a complete @.xyn@ program, attaching source locations to all AST nodes.
parseProgram :: FilePath -> Text -> Either Text (Program SrcLoc)
parseProgram path input =
  case parse (sc *> pProgram <* eof) path input of
    Left err  -> Left (T.pack (errorBundlePretty err))
    Right ast -> Right ast

-- | Parse a standalone expression (useful for testing).
parseExprText :: FilePath -> Text -> Either Text (Expr SrcLoc)
parseExprText path input =
  case parse (sc *> pExpr <* eof) path input of
    Left err  -> Left (T.pack (errorBundlePretty err))
    Right ast -> Right ast

-- | Render a Megaparsec error bundle into human-readable text.
formatParseError :: ParseErrorBundle Text Void -> Text
formatParseError = T.pack . errorBundlePretty

sc :: Parser ()
sc = L.space space1 (L.skipLineComment "--") empty

lexeme :: Parser a -> Parser a
lexeme = L.lexeme sc

symbol :: Text -> Parser Text
symbol = L.symbol sc

getLoc :: Parser SrcLoc
getLoc = do
  pos <- getSourcePos
  pure SrcLoc
    { srcFile = sourceName pos
    , srcLine = unPos (sourceLine pos)
    , srcCol  = unPos (sourceColumn pos)
    }

isAsciiAlpha :: Char -> Bool
isAsciiAlpha ch = isAsciiUpper ch || isAsciiLower ch

isAsciiAlphaNum :: Char -> Bool
isAsciiAlphaNum ch = isAsciiAlpha ch || isDigit ch

pKeyword :: Text -> Parser ()
pKeyword kw = void . lexeme . try $
  string kw <* notFollowedBy (satisfy (\c -> isAsciiAlphaNum c || c == '_'))

pSignedInt :: Parser Int
pSignedInt = lexeme (L.signed (pure ()) L.decimal) <?> "integer"

pSignedInteger :: Parser Integer
pSignedInteger = lexeme (L.signed (pure ()) L.decimal) <?> "integer"

pIdent :: Parser Text
pIdent = lexeme $ do
  c  <- satisfy (\ch -> isAsciiAlpha ch || ch == '_') <?> "identifier"
  cs <- takeWhileP (Just "identifier character") (\ch -> isAsciiAlphaNum ch || ch == '_')
  let ident = T.cons c cs
  if ident `elem` reservedWords
    then fail ("reserved keyword \"" <> T.unpack ident <> "\" cannot be used as a pattern name")
    else pure ident

pStringLit :: Parser Text
pStringLit = lexeme (char '"' *> (T.pack <$> many pStrChar) <* char '"') <?> "string literal"
  where
    pStrChar =
      (char '\\' *> pEscape)
        <|> satisfy (\c -> c /= '"' && c /= '\\' && c /= '\n' && c /= '\r')
    pEscape = choice
      [ char '"'  $> '"'
      , char '\\' $> '\\'
      , char 'n'  $> '\n'
      , char 'r'  $> '\r'
      , char 't'  $> '\t'
      , char 'u'  *> char '{' *> pHexChar <* char '}'
      ]
    pHexChar = do
      digits <- some hexDigitChar
      let code = foldl (\acc d -> acc * 16 + digitToInt d) 0 digits
      if code <= 0x10FFFF
        then pure (chr code)
        else fail "Unicode escape out of range"

pProgram :: Parser (Program SrcLoc)
pProgram = Program <$> many pDecl

pDecl :: Parser (Decl SrcLoc)
pDecl = do
  loc <- getLoc
  choice
    [ DTempo loc <$> (pKeyword "tempo" *> pSignedInt)
    , pPatternDecl loc
    , pTrackDecl loc
    ]

pPatternDecl :: SrcLoc -> Parser (Decl SrcLoc)
pPatternDecl loc = do
  pKeyword "pattern"
  name <- pIdent
  void (symbol "=")
  body <- pExpr
  pure (DPattern loc name body)

pTrackDecl :: SrcLoc -> Parser (Decl SrcLoc)
pTrackDecl loc = do
  pKeyword "track"
  name <- pStringLit
  mChan <- optional (pKeyword "channel" *> pSignedInt)
  mProg <- optional (pKeyword "program" *> pSignedInt)
  body <- pExpr
  pure (DTrack loc (TrackDef name mChan mProg body))

pExpr :: Parser (Expr SrcLoc)
pExpr = do
  loc <- getLoc
  choice
    [ pNote loc
    , pRest loc
    , pChord loc
    , pRef loc
    , pSeq loc
    , pPar loc
    , pRepeat loc
    , pTranspose loc
    , pReverse loc
    , pEvery loc
    , pVelocity loc
    ] <?> "pattern expression"

pNote :: SrcLoc -> Parser (Expr SrcLoc)
pNote loc = do
  p <- pPitch
  void (symbol ":")
  d <- pRawDur
  pure (ENote loc p d)

pRest :: SrcLoc -> Parser (Expr SrcLoc)
pRest loc = do
  void (symbol "~")
  void (symbol ":")
  d <- pRawDur
  pure (ERest loc d)

pChord :: SrcLoc -> Parser (Expr SrcLoc)
pChord loc = do
  void (symbol "[")
  ps <- some pPitch
  void (symbol "]")
  void (symbol ":")
  d <- pRawDur
  case NE.nonEmpty ps of
    Nothing -> fail "chord must contain at least one pitch"
    Just ne -> pure (EChord loc ne d)

pRef :: SrcLoc -> Parser (Expr SrcLoc)
pRef loc = do
  void (char '@')
  name <- pIdent
  pure (ERef loc name)

pSeq :: SrcLoc -> Parser (Expr SrcLoc)
pSeq loc = do
  void (symbol "{")
  xs <- many pExpr
  void (symbol "}")
  pure (ESeq loc xs)

pPar :: SrcLoc -> Parser (Expr SrcLoc)
pPar loc = do
  pKeyword "par"
  void (symbol "{")
  branches <- sepBy1 (many pExpr) (symbol "|")
  void (symbol "}")
  case NE.nonEmpty branches of
    Nothing -> fail "par block must contain at least one branch"
    Just ne -> pure (EPar loc ne)

pRepeat :: SrcLoc -> Parser (Expr SrcLoc)
pRepeat loc = do
  pKeyword "repeat"
  n <- pSignedInt
  body <- pExpr
  pure (ERepeat loc n body)

pTranspose :: SrcLoc -> Parser (Expr SrcLoc)
pTranspose loc = do
  pKeyword "transpose"
  k <- pSignedInt
  body <- pExpr
  pure (ETranspose loc k body)

pReverse :: SrcLoc -> Parser (Expr SrcLoc)
pReverse loc = do
  pKeyword "reverse"
  body <- pExpr
  pure (EReverse loc body)

pEvery :: SrcLoc -> Parser (Expr SrcLoc)
pEvery loc = do
  pKeyword "every"
  n <- pSignedInt
  void (symbol "(")
  tr <- pTransform
  void (symbol ")")
  body <- pExpr
  pure (EEvery loc n tr body)

pVelocity :: SrcLoc -> Parser (Expr SrcLoc)
pVelocity loc = do
  pKeyword "velocity"
  v <- pSignedInt
  body <- pExpr
  pure (EVelocity loc v body)

pTransform :: Parser Transform
pTransform = choice
  [ TrTranspose <$> (pKeyword "transpose" *> pSignedInt)
  , TrReverse   <$  pKeyword "reverse"
  ] <?> "transform (transpose <k> or reverse)"

pPitch :: Parser Pitch
pPitch = lexeme (do
  n   <- pNoteName
  acc <- pAccidental
  oct <- L.signed (pure ()) L.decimal <?> "octave integer (e.g. 4)"
  pure (Pitch n acc oct)) <?> "pitch (e.g. C4, F#3, Bb4)"

pNoteName :: Parser NoteName
pNoteName = choice
  [ char 'C' $> C
  , char 'D' $> D
  , char 'E' $> E
  , char 'F' $> F
  , char 'G' $> G
  , char 'A' $> A
  , char 'B' $> B
  ]

pAccidental :: Parser Accidental
pAccidental = choice
  [ char '#' $> Sharp
  , char 'b' $> Flat
  , pure Natural
  ]

pRawDur :: Parser RawDur
pRawDur = do
  num <- pSignedInteger <?> "duration numerator"
  den <- fromMaybe 1 <$> optional (symbol "/" *> (pSignedInteger <?> "duration denominator"))
  pure (RawDur num den)
