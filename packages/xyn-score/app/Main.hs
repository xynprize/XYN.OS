module Main (main) where

import Control.Exception (IOException, try)
import qualified Data.Text as T
import qualified Data.Text.IO as TIO
import Options.Applicative
import System.Exit (exitFailure)
import System.IO (stderr)
import XynScore.Checker (checkProgram, formatCheckErrors)
import XynScore.Eval (ScoreEvents, evalProgram, formatEventsText)
import XynScore.Midi (formatMidiError, writeScoreMidi)
import XynScore.Parser (parseProgram)

data Command
  = CmdBuild !FilePath !FilePath
  | CmdEvents !FilePath

optsParser :: Parser Command
optsParser =
  hsubparser
    ( command "build"
        ( info (buildCmd <**> helper)
            (progDesc "Compile a .xyn score to a Standard MIDI File (.mid)")
        )
        <> command "events"
          ( info (eventsCmd <**> helper)
              (progDesc "Parse, check, and print evaluated timed note events")
          )
    )
  where
    buildCmd =
      CmdBuild
        <$> argument str (metavar "INPUT.xyn" <> help "Input xyn-score source file")
        <*> strOption
          ( long "output"
              <> short 'o'
              <> metavar "OUTPUT.mid"
              <> help "Output Standard MIDI File path"
          )

    eventsCmd =
      CmdEvents
        <$> argument str (metavar "INPUT.xyn" <> help "Input xyn-score source file")

main :: IO ()
main = do
  cmd <-
    execParser $
      info (optsParser <**> helper)
        ( fullDesc
            <> progDesc "xyn-score: declarative music pattern compiler (events & MIDI)"
            <> header "xyn-score - tiny music pattern language"
        )
  case cmd of
    CmdBuild inPath outPath -> do
      score <- compileOrDie inPath
      res <- writeScoreMidi outPath score
      case res of
        Left err -> dieText (formatMidiError err)
        Right () -> pure ()
    CmdEvents inPath -> do
      score <- compileOrDie inPath
      TIO.putStr (formatEventsText score)

compileOrDie :: FilePath -> IO ScoreEvents
compileOrDie path = do
  eSrc <- try (TIO.readFile path) :: IO (Either IOException T.Text)
  src <- case eSrc of
    Left ioErr -> dieText ("failed to read " <> T.pack path <> ": " <> T.pack (show ioErr))
    Right txt  -> pure txt
  ast <- case parseProgram path src of
    Left parseErr -> dieText parseErr
    Right p       -> pure p
  checked <- case checkProgram ast of
    Left chkErrs -> dieText (formatCheckErrors chkErrs)
    Right cp     -> pure cp
  pure (evalProgram checked)

dieText :: T.Text -> IO a
dieText msg = do
  TIO.hPutStrLn stderr msg
  exitFailure
